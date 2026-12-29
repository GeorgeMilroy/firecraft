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
//! members that the record of UX-024 holds; nothing here stores it. Taking one back checks it
//! first ([`Workspace::from_session`]): a session the app could never have written is refused
//! whole, and what an older build or a removed connection explains is repaired.
//!
//! A tab, a pane and a split are named by a number that is never given twice in one run of the
//! app: a workspace made from another ([`Workspace::from_session`], [`Workspace::cleared`])
//! goes on counting from it, so an action, a dialog or a tab's content kept under an old number
//! can never reach a new tab.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;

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

    /// Its number, by which the meter tells the tabs apart (PRD-050).
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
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

    /// Its number, by which a view tells the panes apart.
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// A split of the layout, for the life of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SplitId(u64);

impl SplitId {
    /// Its number, by which a view tells the splits apart.
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// The type of a tab (UX-306), by the name the session keeps: lower-case words joined by dots,
/// such as `connection.overview`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KindId(Cow<'static, str>);

impl KindId {
    /// The overview of a connection (UX-361): never replaced by another resource (UX-020).
    pub const OVERVIEW: Self = Self(Cow::Borrowed(wire!("connection.overview")));

    /// The result of a query on several targets (FS-300): it holds what no other tab can show
    /// again, so nothing replaces it either (UX-020).
    pub const QUERY_RESULT: Self = Self(Cow::Borrowed(wire!("firestore.query_result")));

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

    /// Whether opening a resource leaves such a tab as it is (UX-020).
    #[must_use]
    pub fn stays(&self) -> bool {
        self.is_overview() || *self == Self::QUERY_RESULT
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
    pub view: Option<Arc<str>>,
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

    /// Every resource it can show again: the one it shows, and those of its history.
    pub fn visits(&self) -> impl Iterator<Item = &Visit> {
        let history = self.back.iter().chain(&self.forward);
        std::iter::once(&self.visit).chain(history)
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
    /// The number it had: what was kept for it beside the model is found by it.
    pub tab: TabId,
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
        Self::counting_from(1)
    }

    /// One pane, without tabs, whose numbers start at `next`.
    fn counting_from(next: u64) -> Self {
        let mut workspace = Self {
            layout: Layout::Pane(PaneId(0)),
            panes: Vec::new(),
            focused: PaneId(0),
            closed: Vec::new(),
            next,
        };
        let pane = PaneId(workspace.fresh());
        workspace.layout = Layout::Pane(pane);
        workspace.panes.push(Pane::new(pane));
        workspace.focused = pane;
        workspace
    }

    /// One pane, without tabs and with nothing in **Recently closed**, that goes on counting
    /// from this workspace: what replaces it when every tab is closed at once.
    #[must_use]
    pub fn cleared(&self) -> Self {
        Self::counting_from(self.next)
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
                    && !focused.visit.place.kind.stays()
                    && !place.kind.stays() =>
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
                tab,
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
        let title = custom_title(title);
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

    /// Has `tab` named after `place` from now on, with all that it shows as it is: a result of
    /// several targets whose first one went (CON-136).
    pub fn rehome(&mut self, tab: TabId, place: Place) {
        if let Some(kept) = self.tab_mut(tab) {
            kept.visit.place = place;
        }
    }

    /// Shows the same path of `tab` in another database of its connection, not loaded: what a
    /// tab offers whose connection is not known to have its database (UX-309).
    pub fn change_database(&mut self, tab: TabId, database: &str) -> bool {
        match self.tab_mut(tab) {
            Some(kept) if kept.visit.place.database.as_deref() != Some(database) => {
                kept.visit.place.database = Some(database.to_owned());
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

    /// Whether the pane of `tab` can be split in `direction` where the workspace is `area`, and
    /// if not, why (UX-022). It cannot when any pane, the new one included, would be smaller
    /// than the smallest a pane may be, whatever the ratios: the whole tree with the new split
    /// must fit `area` at its minimum, and so must both halves of the pane split.
    pub fn can_split(
        &self,
        tab: TabId,
        direction: Direction,
        area: Area,
    ) -> Result<(), SplitRefusal> {
        let Some((split, _)) = self.locate(tab) else {
            return Err(SplitRefusal::NothingToSplit);
        };
        if self.panes.len() >= limits::MAX_PANES {
            return Err(SplitRefusal::TooMany);
        }
        let mut after = self.layout.clone();
        let mut replacement = Some(Layout::Split(Box::new(Split {
            id: SplitId(0),
            direction,
            ratio: limits::SPLIT_RATIO,
            first: Layout::Pane(split),
            second: Layout::Pane(PaneId(0)),
        })));
        let (min_width, min_height) = if after.replace_pane(split, &mut replacement) {
            after.min_size()
        } else {
            return Err(SplitRefusal::NothingToSplit);
        };
        if min_width > area.width || min_height > area.height {
            return Err(SplitRefusal::TooSmall);
        }
        let mut arrangement = Arrangement::default();
        self.layout.arrange(area, &mut arrangement);
        let Some((_, pane)) = arrangement.panes.iter().find(|(pane, _)| *pane == split) else {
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

    /// Splits the pane of `tab` in `direction` (UX-022): the new pane shows a duplicate of
    /// `tab`, not loaded, and takes the focus. The size is not checked here: the caller asks
    /// [`Workspace::can_split`] first. Returns the new pane and its tab.
    pub fn split(
        &mut self,
        tab: TabId,
        direction: Direction,
    ) -> Result<(PaneId, TabId), SplitRefusal> {
        let (old, _) = self.locate(tab).ok_or(SplitRefusal::NothingToSplit)?;
        let visit = self
            .tab(tab)
            .map(|kept| kept.visit.clone())
            .ok_or(SplitRefusal::NothingToSplit)?;
        if self.panes.len() >= limits::MAX_PANES {
            return Err(SplitRefusal::TooMany);
        }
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
    /// **Recently closed**, and what it held of them goes too (CON-136), as do the places of it
    /// that the other tabs could go back or forward to. Returns the tabs closed.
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
        for tab in self.panes.iter_mut().flat_map(|pane| &mut pane.tabs) {
            for history in [&mut tab.back, &mut tab.forward] {
                history.retain(|visit| visit.place.connection != connection);
            }
        }
        gone
    }

    /// Every connection that something of the workspace is of: its tabs, the places that they can
    /// go back or forward to, and the tabs that were closed.
    #[must_use]
    pub fn connections(&self) -> BTreeSet<&str> {
        let open = self.tabs().into_iter().flat_map(Tab::visits);
        let closed = self.closed.iter().map(|closed| &closed.visit);
        open.chain(closed)
            .map(|visit| visit.place.connection.as_str())
            .collect()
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

    /// The workspace that `session` gives back (UX-024), in place of `before`: its panes,
    /// splits and tabs in order, every tab not loaded and with an empty history, nothing in
    /// **Recently closed**, and numbers that go on from `before`'s, so that no tab, pane or
    /// split is ever given a number `before` gave (a content, a dialog or an action kept under
    /// an old number reaches nothing).
    ///
    /// The session is checked before anything is built ([`Session::check`]). Refused whole, as
    /// a record the app could never have written ([`Unreadable`]):
    ///
    /// - more than four panes (UX-022), empty ones included;
    /// - a split tree deeper than four panes can make it (three splits).
    ///
    /// Two more cases cannot be written in this type and so need no check: a split always has
    /// two parts, and a tab is named only by its place in its pane, never by a number of its
    /// own, so no tab can be named twice.
    ///
    /// Repaired, because an older build, a removed connection (CON-136) or rounding explains
    /// them:
    ///
    /// - a ratio that is not a number, or is outside 0 to 1, takes the default
    ///   ([`limits::SPLIT_RATIO`]);
    /// - a pane without tabs is removed, its place going to its neighbor;
    /// - a custom title is taken as **Rename** takes one: trimmed, at most
    ///   [`limits::TITLE_CHARACTERS`] characters, an empty one giving the automatic title;
    /// - the focus names a tab by its place in the record, and stays on that tab when pinned
    ///   tabs are moved first; a focus that names no tab goes to the first tab of its pane, or
    ///   of the first pane when its pane names none.
    ///
    /// Every other pane shows its first tab.
    ///
    /// # Errors
    ///
    /// [`Unreadable`] when the session is refused: the caller then starts without tabs, as
    /// UX-024 says of a record that cannot be read.
    pub fn from_session(session: &Session, before: &Self) -> Result<Self, Unreadable> {
        session.check()?;
        let mut workspace = Self {
            layout: Layout::Pane(PaneId(0)),
            panes: Vec::new(),
            focused: PaneId(0),
            closed: Vec::new(),
            next: before.next,
        };
        // The numbers given to each pane's tabs of the record, in the record's order: what the
        // session's focus names.
        let mut named: Vec<Vec<TabId>> = Vec::new();
        let Some(layout) = workspace.take_layout(&session.layout, &mut named) else {
            return Ok(Self::counting_from(workspace.next));
        };
        workspace.layout = layout;
        let order = workspace.pane_order();
        let first_tab = |workspace: &Self, pane: PaneId| {
            workspace
                .pane(pane)
                .and_then(|kept| kept.tabs.first())
                .map(|tab| tab.id)
        };
        let focus = session
            .focused
            .and_then(|focus| {
                let tabs = named.get(focus.pane)?;
                match tabs.get(focus.tab) {
                    Some(tab) => Some(*tab),
                    None => {
                        let (pane, _) = workspace.locate(*tabs.first()?)?;
                        first_tab(&workspace, pane)
                    }
                }
            })
            .or_else(|| order.first().and_then(|pane| first_tab(&workspace, *pane)));
        workspace.focused = order.first().copied().unwrap_or(PaneId(0));
        if let Some(tab) = focus {
            workspace.focus(tab);
        }
        Ok(workspace)
    }

    /// Builds the part `layout` of a session that [`Session::check`] accepted, so at most
    /// three splits deep: each pane's tabs in order, the pinned ones first. Notes in `named`,
    /// for each pane of the record in reading order, the numbers given to its tabs in the
    /// record's order. A part without tabs gives `None`.
    fn take_layout(
        &mut self,
        layout: &SessionLayout,
        named: &mut Vec<Vec<TabId>>,
    ) -> Option<Layout> {
        match layout {
            SessionLayout::Pane(tabs) => {
                let mut ids = Vec::new();
                let id = PaneId(self.fresh());
                let mut pane = Pane::new(id);
                for kept in tabs {
                    let tab = TabId(self.fresh());
                    let mut restored = Tab::new(tab, kept.visit());
                    restored.title = custom_title(kept.title.as_deref());
                    restored.pinned = kept.pinned;
                    pane.insert(pane.tabs.len(), restored);
                    ids.push(tab);
                }
                named.push(ids);
                if pane.tabs.is_empty() {
                    return None;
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
                let first = self.take_layout(first, named);
                let second = self.take_layout(second, named);
                match (first, second) {
                    (Some(first), Some(second)) => Some(Layout::Split(Box::new(Split {
                        id: SplitId(self.fresh()),
                        direction: *direction,
                        ratio: if (0.0..=1.0).contains(ratio) {
                            *ratio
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

/// A custom title as **Rename** and a restored session take it (UX-307): trimmed, at most
/// [`limits::TITLE_CHARACTERS`] characters; empty, or only spaces, gives the automatic title
/// back (`None`).
#[must_use]
pub fn custom_title(title: Option<&str>) -> Option<String> {
    title
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(|title| title.chars().take(limits::TITLE_CHARACTERS).collect())
}

/// Why a session is refused whole (UX-024): it holds what the app could never have written,
/// so it is a record that cannot be read, and the app starts without tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// More panes than the window holds (UX-022).
    TooManyPanes,
    /// A split tree deeper than four panes can make it.
    TooDeep,
}

/// The deepest a split tree of [`limits::MAX_PANES`] panes can be: one split fewer than panes.
const MAX_DEPTH: usize = limits::MAX_PANES.saturating_sub(1);

/// The workspace as the `workspace_session` record holds it (UX-024; spec 004, "Workspace
/// session"): the panes as a split tree, each with its tabs in order, and the focused tab.
/// Nothing else: not whether a tab is loaded, not its history, not **Recently closed**.
///
/// A session read from a record may be damaged or hostile. [`Workspace::from_session`] checks
/// it with [`Session::check`] before it walks the tree, and dropping a [`SessionLayout`] never
/// recurses, so no depth of tree overflows the stack there. The derived comparison, copy and
/// `Debug` do recurse, one level of the tree at a time: use them on a session that
/// [`Session::check`] accepted, or that [`Workspace::session`] gave. The package that reads
/// the record bounds the depth of its text in the same way while it parses it, so that a tree
/// deeper than [`Session::check`] accepts is refused before it is built.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub layout: SessionLayout,
    /// The focused tab, by the place of its pane in reading order and its place in the pane.
    pub focused: Option<SessionFocus>,
}

impl Session {
    /// Checks that the app could have written this session: at most [`limits::MAX_PANES`]
    /// panes, empty ones included, and so at most three splits deep. The tree is walked with
    /// a list of its own, never by recursion, and the walk stops at the first part past either
    /// limit, so a tree of any depth is checked in little memory.
    ///
    /// # Errors
    ///
    /// [`Unreadable`] when it holds more panes or more depth than that.
    pub fn check(&self) -> Result<(), Unreadable> {
        let mut waiting = vec![(&self.layout, 0_usize)];
        let mut panes = 0_usize;
        while let Some((part, depth)) = waiting.pop() {
            if depth > MAX_DEPTH {
                return Err(Unreadable::TooDeep);
            }
            match part {
                SessionLayout::Pane(_) => {
                    panes = panes.saturating_add(1);
                    if panes > limits::MAX_PANES {
                        return Err(Unreadable::TooManyPanes);
                    }
                }
                SessionLayout::Split { first, second, .. } => {
                    let below = depth.saturating_add(1);
                    waiting.push((second, below));
                    waiting.push((first, below));
                }
            }
        }
        Ok(())
    }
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

/// Dropping a tree takes its parts apart one by one with a list of its own, so that a tree
/// thousands of splits deep, as a damaged record may hold, is freed without recursion.
impl Drop for SessionLayout {
    fn drop(&mut self) {
        let mut parts = Vec::new();
        take_parts(self, &mut parts);
        while let Some(mut part) = parts.pop() {
            take_parts(&mut part, &mut parts);
            // `part` is now a pane or a split of two empty panes: dropping it goes one level
            // down at most.
        }
    }
}

/// Moves the two parts of `part`, when it is a split, to `into`, leaving empty panes behind.
fn take_parts(part: &mut SessionLayout, into: &mut Vec<SessionLayout>) {
    if let SessionLayout::Split { first, second, .. } = part {
        into.push(core::mem::replace(
            &mut **first,
            SessionLayout::Pane(Vec::new()),
        ));
        into.push(core::mem::replace(
            &mut **second,
            SessionLayout::Pane(Vec::new()),
        ));
    }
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
    pub view: Option<Arc<str>>,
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
            workspace.can_split_focused(Direction::Right, WIDE),
            Err(SplitRefusal::NothingToSplit)
        );
        let tab = opened(&mut workspace, document("alpha", "a"), true);
        assert_eq!(workspace.can_split_focused(Direction::Right, WIDE), Ok(()));
        let (pane, copy) = workspace.split_focused(Direction::Right).unwrap();
        assert_ne!(copy, tab);
        assert_eq!(workspace.focused_pane(), pane);
        assert_eq!(workspace.pane_count(), 2);
        workspace.split_focused(Direction::Below).unwrap();
        workspace.split_focused(Direction::Right).unwrap();
        assert_eq!(workspace.pane_count(), 4);
        assert_eq!(
            workspace.can_split_focused(Direction::Right, WIDE),
            Err(SplitRefusal::TooMany)
        );
        // A narrow window refuses a split that would make a pane narrower than its minimum.
        let mut narrow = Workspace::new();
        opened(&mut narrow, document("alpha", "a"), true);
        let small = Area::new(0.0, 0.0, 400.0, 300.0);
        assert_eq!(
            narrow.can_split_focused(Direction::Right, small),
            Err(SplitRefusal::TooSmall)
        );
        assert_eq!(
            narrow.can_split_focused(Direction::Below, small),
            Err(SplitRefusal::TooSmall)
        );
    }

    #[test]
    fn panes_are_arranged_with_their_ratio_and_a_pane_left_empty_closes() {
        firecraft_testkit::covers!("UX-022");
        let mut workspace = Workspace::new();
        let first_pane = workspace.focused_pane();
        let tab = opened(&mut workspace, document("alpha", "a"), true);
        let (second_pane, copy) = workspace.split_focused(Direction::Right).unwrap();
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

    /// UX-306: every tab has a type. The model keeps it with each entry of the history, so a
    /// tab never shows a resource under another type's icon or name; the icon and the name in
    /// the description are proven through the shell.
    #[test]
    fn every_tab_keeps_its_type_across_its_history() {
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
    fn a_tab_whose_pane_is_gone_reopens_in_the_focused_pane() {
        firecraft_testkit::covers!("UX-308");
        let mut workspace = Workspace::new();
        let left = workspace.focused_pane();
        let first = opened(&mut workspace, document("alpha", "first"), true);
        opened(&mut workspace, document("alpha", "last"), true);
        let (gone, copy) = workspace.split(first, Direction::Right).unwrap();
        // The only tab of its pane: the pane goes with it.
        assert!(workspace.close(copy, "first".to_owned()));
        assert!(workspace.pane(gone).is_none());
        workspace.focus(first);
        let again = workspace.reopen(0).unwrap();
        assert_eq!(workspace.pane_order(), [left]);
        assert_eq!(workspace.focused_pane(), left);
        // It comes right after the tab in front, and is in front itself.
        assert_eq!(titles(&workspace, left), ["first", "first", "last"]);
        assert_eq!(workspace.locate(again), Some((left, 1)));
        assert_eq!(workspace.pane(left).unwrap().focused(), Some(again));
        assert!(workspace.closed().is_empty());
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
        visit.detail.view = Some("columns".into());
        let kept = opened(&mut workspace, visit.clone(), true);
        workspace.rename(kept, Some("Kept"));
        workspace.set_pinned(kept, true);
        for (index, tab) in tabs.iter().enumerate() {
            workspace.close(*tab, index.to_string());
        }
        workspace.close(kept, "Kept".to_owned());
        assert_eq!(workspace.closed().len(), limits::RECENTLY_CLOSED);
        // The one that was closed last comes first.
        let closed = workspace.closed().iter();
        let titles: Vec<&str> = closed.map(|closed| closed.shown_title.as_str()).collect();
        let mut order = vec!["Kept".to_owned()];
        order.extend((6..25).rev().map(|index| index.to_string()));
        assert_eq!(titles, order);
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
        let (second_pane, _) = workspace.split_focused(Direction::Right).unwrap();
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
                view: Some("columns".into()),
                saved_view: Some("Recent".to_owned()),
            },
        );
        workspace.rename(a, Some("Mine"));
        workspace.set_pinned(overview, true);
        workspace.set_loaded(a, true);
        workspace.split_focused(Direction::Right).unwrap();
        let b = opened(&mut workspace, document("beta", "b"), true);
        workspace.split_focused(Direction::Below).unwrap();
        workspace.focus(b);
        workspace.close(overview, "Alpha".to_owned());
        workspace.reopen(0);
        workspace.focus(b);
        let session = workspace.session();
        let restored = Workspace::from_session(&session, &Workspace::new()).unwrap();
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
        let restored = Workspace::from_session(&session, &Workspace::new()).unwrap();
        assert_eq!(restored.pane_count(), 1);
        assert_eq!(restored.tabs().len(), 1);
        assert!(restored.focused_tab().is_some());
        let empty = Workspace::from_session(
            &Session {
                layout: SessionLayout::Pane(Vec::new()),
                focused: None,
            },
            &Workspace::new(),
        )
        .unwrap();
        assert!(empty.is_empty());
    }

    /// UX-365: unsaved edits are held in memory only and are not restored after a restart.
    /// The mark itself, the dot and the description are proven through the shell.
    #[test]
    fn unsaved_edits_are_not_restored_with_the_session() {
        firecraft_testkit::covers!("UX-365");
        let mut workspace = Workspace::new();
        let tab = opened(&mut workspace, document("alpha", "a"), true);
        workspace.set_unsaved(tab, true);
        assert!(workspace.tab(tab).unwrap().unsaved());
        let session = workspace.session();
        assert!(
            !Workspace::from_session(&session, &Workspace::new())
                .unwrap()
                .tab_ids_unsaved(),
            "the session does not hold edits"
        );
    }

    // ----- a session that is damaged or hostile ------------------------------------------------

    fn session_tab(path: &str) -> SessionTab {
        SessionTab::of(&Tab::new(TabId(1), document("alpha", path)))
    }

    /// A chain of `depth` splits, each with an empty pane as its second part, around one pane
    /// with one tab: every empty pane would collapse, so only the depth makes it wrong.
    fn chain(depth: usize, ratio: f32) -> SessionLayout {
        let mut layout = SessionLayout::Pane(vec![session_tab("deep")]);
        for _ in 0..depth {
            layout = SessionLayout::Split {
                direction: Direction::Below,
                ratio,
                first: Box::new(layout),
                second: Box::new(SessionLayout::Pane(Vec::new())),
            };
        }
        layout
    }

    /// Restores a chain `depth` splits deep on a thread with a stack of `stack` bytes, then
    /// drops the session there too. The stack is the size of a main thread, where the app
    /// restores its session: the bound is the check, never a larger stack.
    fn deep_restore(depth: usize, stack: usize, ratio: f32) -> Result<usize, Unreadable> {
        std::thread::Builder::new()
            .stack_size(stack)
            .spawn(move || {
                let session = Session {
                    layout: chain(depth, ratio),
                    focused: Some(SessionFocus { pane: 99, tab: 99 }),
                };
                let restored = Workspace::from_session(&session, &Workspace::new());
                drop(session);
                restored.map(|workspace| workspace.pane_count())
            })
            .unwrap()
            .join()
            .unwrap()
    }

    /// UX-022, UX-024: a session with more panes than the window holds could never have been
    /// written; it is refused whole, empty panes counted, and the caller starts without tabs.
    #[test]
    fn a_session_with_more_than_four_panes_is_refused() {
        firecraft_testkit::covers!("UX-024", "UX-022");
        let mut layout = SessionLayout::Pane(vec![session_tab("p0")]);
        for number in 1..8 {
            layout = SessionLayout::Split {
                direction: Direction::Right,
                ratio: 0.5,
                first: Box::new(layout),
                second: Box::new(SessionLayout::Pane(vec![session_tab(&format!(
                    "p{number}"
                ))])),
            };
        }
        let eight = Session {
            layout,
            focused: None,
        };
        // Seven splits in a chain are also deeper than four panes make: either reason refuses.
        assert!(Workspace::from_session(&eight, &Workspace::new()).is_err());
        let pane = |path: &str| Box::new(SessionLayout::Pane(vec![session_tab(path)]));
        let split = |first, second| {
            Box::new(SessionLayout::Split {
                direction: Direction::Right,
                ratio: 0.5,
                first,
                second,
            })
        };
        // Eight panes only three splits deep.
        let quarter = || split(split(pane("a"), pane("b")), split(pane("c"), pane("d")));
        let balanced = Session {
            layout: *split(quarter(), quarter()),
            focused: None,
        };
        assert_eq!(
            Workspace::from_session(&balanced, &Workspace::new()),
            Err(Unreadable::TooManyPanes)
        );
        // Five panes of which one is empty: still more than the app could have written.
        let five = Session {
            layout: *split(
                split(pane("a"), pane("b")),
                split(
                    split(pane("c"), pane("d")),
                    Box::new(SessionLayout::Pane(Vec::new())),
                ),
            ),
            focused: None,
        };
        assert_eq!(
            Workspace::from_session(&five, &Workspace::new()),
            Err(Unreadable::TooManyPanes)
        );
        // Four panes three splits deep, the deepest the app makes, are taken back.
        let four = Session {
            layout: *split(pane("a"), split(pane("b"), split(pane("c"), pane("d")))),
            focused: None,
        };
        assert_eq!(
            Workspace::from_session(&four, &Workspace::new())
                .map(|workspace| workspace.pane_count()),
            Ok(4)
        );
    }

    /// UX-024: a split tree deeper than four panes can make is refused, however deep, before
    /// it is walked, and dropping it never recurses: two thousand splits on the 1 MiB stack of
    /// the Windows main thread.
    #[test]
    fn a_session_two_thousand_splits_deep_is_refused_on_a_small_stack() {
        firecraft_testkit::covers!("UX-024");
        assert_eq!(deep_restore(2_000, 1 << 20, 0.5), Err(Unreadable::TooDeep));
        // Four splits, one more than four panes can make, are refused as well.
        assert_eq!(deep_restore(4, 1 << 20, 0.5), Err(Unreadable::TooDeep));
        assert_eq!(deep_restore(3, 1 << 20, 0.5), Ok(1));
    }

    /// The same, ten thousand deep with ratios that are not numbers and a focus out of range,
    /// on 1 MiB.
    #[test]
    fn a_session_ten_thousand_splits_deep_is_refused_on_a_small_stack() {
        firecraft_testkit::covers!("UX-024");
        assert_eq!(
            deep_restore(10_000, 1 << 20, f32::NAN),
            Err(Unreadable::TooDeep)
        );
    }

    /// The same, a hundred thousand deep, on the 8 MiB stack of a main thread on Linux and
    /// macOS.
    #[test]
    fn a_session_a_hundred_thousand_splits_deep_is_refused_on_an_8_mib_stack() {
        firecraft_testkit::covers!("UX-024");
        assert_eq!(
            deep_restore(100_000, 8 << 20, 0.5),
            Err(Unreadable::TooDeep)
        );
    }

    /// UX-024: what an older build or rounding explains is repaired: a ratio that is not a
    /// number or is outside 0 to 1 takes the default, one within it is kept.
    #[test]
    fn a_session_ratio_out_of_range_takes_the_default() {
        firecraft_testkit::covers!("UX-024", "UX-022");
        for (written, restored) in [
            (f32::NAN, limits::SPLIT_RATIO),
            (f32::INFINITY, limits::SPLIT_RATIO),
            (-0.25, limits::SPLIT_RATIO),
            (1.5, limits::SPLIT_RATIO),
            (0.25, 0.25),
            (0.0, 0.0),
            (1.0, 1.0),
        ] {
            let session = Session {
                layout: SessionLayout::Split {
                    direction: Direction::Right,
                    ratio: written,
                    first: Box::new(SessionLayout::Pane(vec![session_tab("a")])),
                    second: Box::new(SessionLayout::Pane(vec![session_tab("b")])),
                },
                focused: None,
            };
            let workspace = Workspace::from_session(&session, &Workspace::new()).unwrap();
            let Layout::Split(split) = workspace.layout() else {
                panic!("the split was not restored for {written}");
            };
            assert_eq!(split.ratio.to_bits(), restored.to_bits(), "{written}");
        }
    }

    /// UX-307, UX-024: a restored custom title obeys the rules of **Rename**: trimmed, at most
    /// 120 characters, and a blank one gives the automatic title back.
    #[test]
    fn a_restored_custom_title_obeys_the_rules_of_rename() {
        firecraft_testkit::covers!("UX-307", "UX-024");
        let mut blank = session_tab("a");
        blank.title = Some("   ".to_owned());
        let mut huge = session_tab("b");
        huge.title = Some("x".repeat(2 * 1024 * 1024));
        let mut padded = session_tab("c");
        padded.title = Some("  Orders ".to_owned());
        let session = Session {
            layout: SessionLayout::Pane(vec![blank, huge, padded]),
            focused: None,
        };
        let workspace = Workspace::from_session(&session, &Workspace::new()).unwrap();
        let tabs = workspace.tabs();
        assert_eq!(tabs[0].custom_title(), None);
        assert_eq!(
            tabs[1].custom_title().map(|title| title.chars().count()),
            Some(limits::TITLE_CHARACTERS)
        );
        assert_eq!(tabs[2].custom_title(), Some("Orders"));
    }

    /// UX-024: the focus names its tab by identity, so moving the pinned tabs first does not
    /// move it; a focus that names no tab goes to the first tab of its pane, or of the first
    /// pane when its pane is not there.
    #[test]
    fn a_restored_focus_stays_on_its_tab_or_goes_to_the_first_of_its_pane() {
        firecraft_testkit::covers!("UX-024");
        let mut pinned = session_tab("pinned");
        pinned.pinned = true;
        let focused = |focused: Option<SessionFocus>| {
            let session = Session {
                layout: SessionLayout::Split {
                    direction: Direction::Right,
                    ratio: 0.5,
                    first: Box::new(SessionLayout::Pane(vec![session_tab("one")])),
                    second: Box::new(SessionLayout::Pane(vec![
                        session_tab("plain"),
                        pinned.clone(),
                    ])),
                },
                focused,
            };
            let workspace = Workspace::from_session(&session, &Workspace::new()).unwrap();
            workspace
                .focused_tab()
                .and_then(|tab| tab.visit().place.path.clone())
        };
        let at = |pane, tab| Some(SessionFocus { pane, tab });
        assert_eq!(focused(at(1, 0)).as_deref(), Some("plain"));
        assert_eq!(focused(at(1, 1)).as_deref(), Some("pinned"));
        // A tab out of range: the first of its pane, which is the pinned one now.
        assert_eq!(focused(at(1, 7)).as_deref(), Some("pinned"));
        // A pane out of range, or no focus at all: the first tab of the first pane.
        assert_eq!(focused(at(5, 0)).as_deref(), Some("one"));
        assert_eq!(focused(None).as_deref(), Some("one"));
        // A focus on an empty pane, which is removed: the first pane's first tab.
        let session = Session {
            layout: SessionLayout::Split {
                direction: Direction::Right,
                ratio: 0.5,
                first: Box::new(SessionLayout::Pane(vec![session_tab("one")])),
                second: Box::new(SessionLayout::Pane(Vec::new())),
            },
            focused: at(1, 0),
        };
        let workspace = Workspace::from_session(&session, &Workspace::new()).unwrap();
        assert_eq!(
            workspace
                .focused_tab()
                .unwrap()
                .visit()
                .place
                .path
                .as_deref(),
            Some("one")
        );
    }

    /// UX-024: a restore never gives a tab, a pane or a split a number the workspace it
    /// replaces gave, so nothing kept under an old number reaches a restored tab; nor does a
    /// workspace emptied after all data was erased.
    #[test]
    fn a_restored_workspace_never_reuses_a_number() {
        firecraft_testkit::covers!("UX-024");
        let mut before = Workspace::new();
        for path in ["a", "b", "c"] {
            opened(&mut before, document("alpha", path), true);
        }
        before.split_focused(Direction::Right).unwrap();
        let session = before.session();
        let old: Vec<TabId> = before.tabs().iter().map(|tab| tab.id()).collect();
        let old_panes = before.pane_order();
        let restored = Workspace::from_session(&session, &before).unwrap();
        for tab in restored.tabs() {
            assert!(!old.contains(&tab.id()), "{:?} given twice", tab.id());
        }
        for pane in restored.pane_order() {
            assert!(!old_panes.contains(&pane), "{pane:?} given twice");
        }
        let mut cleared = restored.cleared();
        let fresh = opened(&mut cleared, document("alpha", "d"), true);
        assert!(!old.contains(&fresh));
        assert!(restored.tabs().iter().all(|tab| tab.id() != fresh));
        assert!(!restored.pane_order().contains(&cleared.focused_pane()));
    }

    /// UX-022: a split is refused whenever a pane would be smaller than its minimum, whatever
    /// pane is focused: here two panes side by side in a window too narrow for both, where the
    /// first is drawn at its minimum and the tree no longer fits.
    #[test]
    fn a_split_is_refused_when_the_panes_would_not_keep_their_minimum() {
        firecraft_testkit::covers!("UX-022");
        let mut workspace = Workspace::new();
        let first = opened(&mut workspace, document("alpha", "a"), true);
        workspace.split_focused(Direction::Right).unwrap();
        let small = Area::new(0.0, 0.0, 400.0, 900.0);
        assert_eq!(
            workspace.can_split(first, Direction::Below, small),
            Err(SplitRefusal::TooSmall)
        );
        assert_eq!(
            workspace.can_split(first, Direction::Right, small),
            Err(SplitRefusal::TooSmall)
        );
        // Wide enough for the two, a split below of the first is allowed.
        let fits = Area::new(0.0, 0.0, 480.0, 900.0);
        assert_eq!(workspace.can_split(first, Direction::Below, fits), Ok(()));
        // Three panes side by side need 720 points.
        assert_eq!(
            workspace.can_split(first, Direction::Right, Area::new(0.0, 0.0, 719.0, 900.0)),
            Err(SplitRefusal::TooSmall)
        );
    }

    /// UX-022, UX-028: a split acts on the pane of the tab it is asked for, and shows a copy of
    /// that tab, whichever tab its pane shows.
    #[test]
    fn a_split_copies_the_tab_it_is_asked_for() {
        firecraft_testkit::covers!("UX-022");
        let mut workspace = Workspace::new();
        let a = opened(&mut workspace, document("alpha", "a"), true);
        let _c = opened(&mut workspace, document("alpha", "c"), true);
        let (pane, copy) = workspace.split(a, Direction::Right).unwrap();
        assert_eq!(workspace.focused_pane(), pane);
        assert_eq!(
            workspace.tab(copy).unwrap().visit().place.path.as_deref(),
            Some("a")
        );
    }

    // ----- the model, driven at random ---------------------------------------------------------

    /// A small generator of the steps: the same seed gives the same steps.
    struct Steps(u64);

    impl Steps {
        fn below(&mut self, n: usize) -> usize {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            if n == 0 {
                0
            } else {
                usize::try_from(x.checked_rem(u64::try_from(n).unwrap()).unwrap()).unwrap()
            }
        }
    }

    fn layout_depth(layout: &Layout) -> usize {
        match layout {
            Layout::Pane(_) => 0,
            Layout::Split(split) => {
                assert!(split.ratio.is_finite() && (0.0..=1.0).contains(&split.ratio));
                layout_depth(&split.first)
                    .max(layout_depth(&split.second))
                    .saturating_add(1)
            }
        }
    }

    fn holds(workspace: &Workspace, context: &str) {
        let order = workspace.pane_order();
        assert!(workspace.pane_count() <= limits::MAX_PANES, "{context}");
        assert_eq!(order.len(), workspace.pane_count(), "{context}");
        assert!(layout_depth(workspace.layout()) <= MAX_DEPTH, "{context}");
        assert!(
            workspace.pane(workspace.focused_pane()).is_some(),
            "{context}"
        );
        let mut seen = std::collections::BTreeSet::new();
        for id in &order {
            let pane = workspace.pane(*id).unwrap();
            if order.len() > 1 {
                assert!(!pane.tabs().is_empty(), "an empty pane kept {context}");
            }
            match pane.focused() {
                Some(shown) => assert!(pane.tabs().iter().any(|tab| tab.id() == shown)),
                None => assert!(pane.tabs().is_empty(), "{context}"),
            }
            let pinned = pane.tabs().iter().take_while(|tab| tab.pinned()).count();
            assert!(
                pane.tabs()[pinned..].iter().all(|tab| !tab.pinned()),
                "{context}"
            );
            for tab in pane.tabs() {
                assert!(seen.insert(tab.id()), "a tab in two places {context}");
                assert!(tab.history_len() <= limits::HISTORY, "{context}");
            }
        }
        if !workspace.is_empty() {
            assert!(workspace.focused_tab().is_some(), "{context}");
        }
        assert!(
            workspace.closed().len() <= limits::RECENTLY_CLOSED,
            "{context}"
        );
    }

    /// UX-021 to UX-024, UX-308: whatever is done, in any order, the workspace keeps its
    /// rules: at most four panes, no empty pane beside others, a focused tab while tabs are
    /// open, no tab in two places, pinned tabs first, at most 50 entries of history and 20
    /// closed tabs, ratios within range; and a session round trip keeps them.
    #[test]
    fn the_workspace_keeps_its_rules_whatever_is_done() {
        firecraft_testkit::covers!("UX-021", "UX-022", "UX-023", "UX-024", "UX-308");
        let area = Area::new(0.0, 0.0, 1920.0, 1080.0);
        for seed in 1..=300_u64 {
            let mut steps = Steps(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut workspace = Workspace::new();
            for step in 0..400 {
                let connection = ["alpha", "beta", "gamma"][steps.below(3)];
                let tabs: Vec<TabId> = workspace.tabs().iter().map(|tab| tab.id()).collect();
                let tab = (!tabs.is_empty()).then(|| tabs[steps.below(tabs.len())]);
                let operation = steps.below(18);
                match (operation, tab) {
                    (0, _) => {
                        let visit = if steps.below(8) == 0 {
                            Visit::at(Place::overview(connection))
                        } else {
                            document(connection, &format!("p{}", steps.below(12)))
                        };
                        workspace.open(visit, steps.below(3) == 0);
                    }
                    (1 | 2, Some(tab)) => {
                        workspace.close(tab, "t".to_owned());
                    }
                    (3, Some(tab)) => {
                        let direction = [Direction::Right, Direction::Below][steps.below(2)];
                        if workspace.can_split(tab, direction, area).is_ok() {
                            workspace.split(tab, direction).unwrap();
                        }
                    }
                    (4, Some(tab)) => {
                        let direction = [Direction::Right, Direction::Below][steps.below(2)];
                        let _ = workspace.split(tab, direction);
                    }
                    (5, Some(tab)) => {
                        let order = workspace.pane_order();
                        let pane = order[steps.below(order.len())];
                        workspace.move_to(tab, pane, steps.below(10));
                    }
                    (6, Some(tab)) => {
                        workspace.move_to_next_pane(tab);
                    }
                    (7, Some(tab)) => {
                        workspace.set_pinned(tab, steps.below(2) == 0);
                    }
                    (8, Some(tab)) => {
                        workspace.move_by(tab, steps.below(2) == 0);
                    }
                    (9, _) => {
                        workspace.reopen(steps.below(25));
                    }
                    (10, Some(tab)) => {
                        workspace.duplicate(tab);
                    }
                    (11, Some(tab)) => {
                        if steps.below(2) == 0 {
                            workspace.back(tab);
                        } else {
                            workspace.forward(tab);
                        }
                    }
                    (12, _) => {
                        workspace.focus_next_pane(steps.below(2) == 0);
                    }
                    (13, Some(tab)) => {
                        workspace.focus(tab);
                    }
                    (14, _) => {
                        workspace.cycle_tab(steps.below(2) == 0);
                    }
                    (15, _) => {
                        if steps.below(6) == 0 {
                            workspace.remove_connection(connection);
                        }
                    }
                    (16, Some(tab)) => {
                        workspace.change_connection(tab, connection);
                    }
                    (17, _) => {
                        let session = workspace.session();
                        workspace = Workspace::from_session(&session, &workspace).unwrap();
                    }
                    _ => {
                        let number = steps.below(10);
                        workspace.go_to_tab((number != 9).then_some(number));
                    }
                }
                holds(
                    &workspace,
                    &format!("seed {seed}, step {step}, operation {operation}"),
                );
            }
        }
    }

    /// UX-023: a visit after going back drops what lay ahead, and the history keeps 50.
    #[test]
    fn a_visit_after_going_back_drops_what_lay_ahead() {
        firecraft_testkit::covers!("UX-023");
        let mut workspace = Workspace::new();
        let tab = opened(&mut workspace, document("a", "0"), true);
        for number in 1..5 {
            workspace.open(document("a", &number.to_string()), false);
        }
        assert!(workspace.back(tab));
        assert!(workspace.back(tab));
        workspace.open(document("a", "x"), false);
        let shown = workspace.tab(tab).unwrap();
        assert!(!shown.can_go_forward());
        assert_eq!(shown.history_len(), 4);
        assert!(workspace.back(tab));
        assert_eq!(
            workspace.tab(tab).unwrap().visit().place.path.as_deref(),
            Some("2")
        );
        for number in 0..100 {
            workspace.open(document("a", &format!("y{number}")), false);
        }
        assert_eq!(workspace.tab(tab).unwrap().history_len(), limits::HISTORY);
    }

    impl Workspace {
        fn tab_ids_unsaved(&self) -> bool {
            self.tabs().iter().any(|tab| tab.unsaved())
        }

        /// What the shell's split asks for: a split of the focused pane's shown tab.
        fn can_split_focused(&self, direction: Direction, area: Area) -> Result<(), SplitRefusal> {
            let tab = self.focused_tab().ok_or(SplitRefusal::NothingToSplit)?.id();
            self.can_split(tab, direction, area)
        }

        fn split_focused(&mut self, direction: Direction) -> Result<(PaneId, TabId), SplitRefusal> {
            let tab = self.focused_tab().ok_or(SplitRefusal::NothingToSplit)?.id();
            self.split(tab, direction)
        }
    }
}
