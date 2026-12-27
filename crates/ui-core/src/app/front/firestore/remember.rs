//! What a tab keeps of its query and its view beyond the documents: for a duplicate, for a tab
//! that is reopened or shows another connection, and for the next start of the app (UX-021,
//! UX-022, UX-024, UX-308, UX-309).
//!
//! The session names a query by its entry in the history, never by its text. The run itself says
//! which entry it became ([`super::collection::Entry`]), once that is written; nothing is looked
//! for. What comes back from the store may be damaged or of another place: a query is taken only
//! when it reads what its tab shows.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use firecraft_engine::commands::query_history::{self, EntryView};
use firecraft_engine::commands::view_state::{MAX_VIEW_BYTES, ViewState};
use firecraft_engine::firestore::PAGE_SIZES;
use firecraft_engine::{Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_model::firestore::query::{Answers, Query, read_query};
use firecraft_model::json::{Style, Value as Json, write};

use super::asking::place_of;
use super::collection::{DataView, Entry, Kept, Outlook, PanelPath, Standing};
use super::columns::{from_json, is_arranged, kept, put_tree, sort_from, sort_json, with_tree};
use super::document::{Document, Section};
use super::library::answers_of;
use super::query::check::{asks_where, elsewhere};
use super::query::index::{part_of, text};
use super::several::QUERY_RESULT;
use super::spot::{Spot, SpotKind};
use super::{Content, Firestore};
use crate::app::connections::Connections;
use crate::app::following::ended;
use crate::app::front::activity::{Timing, Wait};
use crate::app::front::session::{view_joined, view_split};
use crate::app::workspace::model::{Detail, TabId, Visit, Workspace};
use crate::data_views::layout::ColumnLayout;
use crate::data_views::tree_nodes::NodePath;
use crate::tokens::workspace::{SESSION_PAUSE, SESSION_TRIES};
use crate::wire;

/// What there is to say of the query of a restored tab, when it is not as the user left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Returned {
    /// It is being read from the history.
    Reading,
    /// It was written and not run, or not since the whole collection was: nothing names it.
    NeverRun,
    /// Its entry of the history was cleared, has expired or cannot be used here.
    Gone,
    /// The tab was moved to another connection or database before its query was read, which was
    /// not read until the app closed either.
    LeftBehind,
    /// It was changed after its last run, and is as it was run.
    AsRun,
    /// What it was to calculate was not calculated, and nothing kept that.
    WithoutTotals,
    /// The history did not give it a few times, for a reason with this code that may pass. The tab
    /// goes on naming its entry until the user has it asked for again, or loads the tab without.
    Unread(&'static str),
}

impl Returned {
    #[must_use]
    pub fn said(self) -> String {
        match self {
            Self::Reading => tr!("Its query is being read from the history on this device."),
            Self::NeverRun => tr!(
                "The query that was written here was not run last, so it was not kept. The tab \
                 shows the whole collection."
            ),
            Self::Gone => {
                tr!("Its query is not in the history any more. The tab shows the whole collection.")
            }
            Self::LeftBehind => tr!(
                "Its query had not been read from the history when the tab was changed to another \
                 connection or database, so it was not kept. The tab shows the whole collection."
            ),
            Self::AsRun => tr!(
                "Its query was changed after it ran last. It is here as it was run, without those \
                 changes."
            ),
            Self::WithoutTotals => tr!(
                "The counts, sums and averages that were written here were not calculated, so \
                 they were not kept."
            ),
            Self::Unread(code) => tr!(
                "Its query could not be read from the history on this device just now (code \
                 {code}). Try again, or load the whole collection without it.",
                code = code
            ),
        }
    }
}

/// Where a tab was scrolled to (UX-308). In memory only: a restart forgets it (UX-024).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scrolled {
    /// How many rows were above the view, the part of one included; in points at the usual size
    /// where what is shown has no rows of one height.
    pub down: f64,
    /// How far it was scrolled across, in points at the usual size.
    pub across: f64,
}

/// The part of a document that a tab shows, and which of its fields are unfolded there.
#[derive(Clone)]
pub(super) struct Unfolded {
    pub section: Section,
    pub open: HashSet<NodePath>,
}

impl Unfolded {
    fn of(document: &Document) -> Self {
        Self {
            section: document.section,
            open: document.open.clone(),
        }
    }
}

/// How the written query stood to the history when the session was saved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stood {
    /// Nothing was written, or what was run.
    #[default]
    AsRun,
    Edited,
    /// Only what it calculates was written after it ran.
    WithTotals,
    NeverRun,
    /// It ran, and the history has no entry for it, or it is not known.
    NotKept,
    /// It ran in the place that the tab showed before, and was not read since: an entry of
    /// another place cannot be named for this one.
    LeftBehind,
}

impl Stood {
    const ALL: [Self; 6] = [
        Self::AsRun,
        Self::Edited,
        Self::WithTotals,
        Self::NeverRun,
        Self::NotKept,
        Self::LeftBehind,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::AsRun => wire!("as_run"),
            Self::Edited => wire!("edited"),
            Self::WithTotals => wire!("with_totals"),
            Self::NeverRun => wire!("never_run"),
            Self::NotKept => wire!("not_kept"),
            Self::LeftBehind => wire!("left_behind"),
        }
    }

    /// The same, when nothing happened to the query since it was said of it what `returned` says:
    /// the user may not have seen that yet, and is told at the next start again.
    const fn or_still(self, returned: Option<Returned>) -> Self {
        match (self, returned) {
            (Self::AsRun, Some(Returned::NeverRun)) => Self::NeverRun,
            (Self::AsRun, Some(Returned::Gone)) => Self::NotKept,
            (Self::AsRun, Some(Returned::LeftBehind)) => Self::LeftBehind,
            (Self::AsRun, Some(Returned::AsRun)) => Self::Edited,
            (Self::AsRun, Some(Returned::WithoutTotals)) => Self::WithTotals,
            _ => self,
        }
    }
}

/// Whether a view previews maps and arrays, among what a tab keeps of its own.
const PREVIEWS: &str = wire!("previews");

/// What is chosen in the panels, among the same.
const PANELS: &str = wire!("panels");

/// What the details panel shows, among the same.
const DETAILS: &str = wire!("details");

const fn name_of_section(section: Section) -> &'static str {
    match section {
        Section::Fields => wire!("fields"),
        Section::Json => wire!("json"),
        Section::Metadata => wire!("metadata"),
    }
}

const fn name_of(view: DataView) -> &'static str {
    match view {
        DataView::Table => wire!("table"),
        DataView::Tree => wire!("tree"),
        DataView::Json => wire!("json"),
        DataView::Panels => wire!("panels"),
    }
}

/// `present`, a view in the form that the session keeps, with what this build knows of it as it
/// is now; none when there is nothing to keep. What a later build added stays as it is.
fn view_noted(present: Option<&Arc<str>>, looked: &Outlook, stood: Stood) -> Option<Arc<str>> {
    let kept_as_it_is = present;
    let present = present.map(|view| &**view);
    let (mut before, was) = read_view(present);
    // Its name is kept beside it.
    before.saved.clone_from(&looked.saved);
    if before == *looked && was == stood {
        return kept_as_it_is.cloned();
    }
    let none = || String::from("[]");
    let state = present.and_then(view_split).unwrap_or_else(|| ViewState {
        view_kind: String::new(),
        columns: none(),
        sort: none(),
        filter: None,
        preview: String::new(),
    });
    let mut noted = state.clone();
    if before.view != looked.view || state.view_kind.is_empty() {
        name_of(looked.view).clone_into(&mut noted.view_kind);
    }
    if before.sort != looked.sort {
        noted.sort = sort_json(&looked.sort);
    }
    // How cards are shown in a narrow window, and how the query stood, are this tab type's own.
    let cards = if looked.as_table {
        name_of(DataView::Table)
    } else {
        wire!("cards")
    };
    let mut own = match part_of(&state.preview) {
        Some(Json::Object(members)) => members,
        _ => Vec::new(),
    };
    for (key, value) in [(wire!("cards"), cards), (wire!("query"), stood.name())] {
        let value = Json::String(value.to_owned());
        match own.iter_mut().find(|(name, _)| name == key) {
            Some((_, kept)) => *kept = value,
            None => own.push((key.to_owned(), value)),
        }
    }
    // An older build leaves it as it is.
    if before.previews != looked.previews {
        own.retain(|(name, _)| name != PREVIEWS);
        let chosen = looked
            .previews
            .map(|on| (PREVIEWS.to_owned(), Json::Bool(on)));
        own.extend(chosen);
    }
    if before.section != looked.section {
        own.retain(|(name, _)| name != DETAILS);
        let section = name_of_section(looked.section).to_owned();
        own.push((DETAILS.to_owned(), Json::String(section)));
    }
    if before.panels != looked.panels {
        own.retain(|(name, _)| name != PANELS);
        let path = looked.panels.to_text();
        own.extend(path.map(|path| (PANELS.to_owned(), Json::String(path))));
    }
    let tree = |looked: &Outlook| {
        let columns = looked.columns.as_ref();
        columns.map_or((None, None), |it| (it.preview.clone(), it.name_width))
    };
    if tree(&before) != tree(looked) {
        put_tree(&mut own, looked.columns.as_ref());
    }
    noted.preview = write(&Json::Object(own), Style::Compact);
    // A tab whose view takes more room than there is would not be saved at all: it goes without
    // the columns that its rows had longest ago, or without the layout.
    let others = [&noted.view_kind, &noted.sort, &noted.preview].map(String::len);
    let others = others.into_iter().fold(0_usize, usize::saturating_add);
    let others = others.saturating_add(noted.filter.as_ref().map_or(0, String::len));
    let room = MAX_VIEW_BYTES.saturating_sub(others);
    let written = |columns: &Option<ColumnLayout>| {
        let written = columns.as_ref().map(|columns| kept(columns, room));
        written.filter(|it| it.len() <= room).unwrap_or_else(none)
    };
    let columns = written(&looked.columns);
    if columns != written(&before.columns) || noted.columns.len() > room {
        noted.columns = columns;
    }
    Some(view_joined(noted).into())
}

#[cfg(test)]
thread_local! {
    /// How many views were read, for the test that they are not read with every wake.
    pub(super) static VIEWS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What [`view_noted`] wrote. What is not known takes its default.
fn read_view(state: Option<&str>) -> (Outlook, Stood) {
    #[cfg(test)]
    VIEWS_READ.set(VIEWS_READ.get().saturating_add(1));
    let Some(state) = state.and_then(view_split) else {
        return Default::default();
    };
    let view = DataView::KEPT
        .into_iter()
        .find(|view| name_of(*view) == state.view_kind)
        .unwrap_or_default();
    let preview = part_of(&state.preview);
    let own = |name: &str| preview.as_ref().and_then(|own| text(own, name));
    let previews = preview.as_ref().and_then(|own| own.as_object());
    let previews = previews.and_then(|own| own.iter().find(|(name, _)| name == PREVIEWS));
    let stood = Stood::ALL
        .into_iter()
        .find(|stood| own(wire!("query")) == Some(stood.name()))
        .unwrap_or_default();
    let looked = Outlook {
        view,
        as_table: own(wire!("cards")) == Some(name_of(DataView::Table)),
        previews: previews.and_then(|(_, value)| match value {
            Json::Bool(on) => Some(*on),
            _ => None,
        }),
        section: Section::ALL
            .into_iter()
            .find(|section| own(DETAILS) == Some(name_of_section(*section)))
            .unwrap_or_default(),
        panels: own(PANELS)
            .map(|path| Arc::new(PanelPath::from_text(path)))
            .unwrap_or_default(),
        sort: sort_from(&state.sort),
        columns: with_tree(from_json(&state.columns), preview.as_ref()).filter(is_arranged),
        saved: None,
    };
    (looked, stood)
}

/// `looked` as a saved view keeps it (UX-213), without the local filter. Columns for which there is
/// no room are not left out in silence: the engine refuses the whole.
pub(super) fn state_of(looked: &Outlook) -> ViewState {
    let noted = view_noted(None, looked, Stood::AsRun);
    let state = noted.as_deref().and_then(view_split);
    let mut state = state.unwrap_or_else(|| ViewState {
        view_kind: name_of(looked.view).to_owned(),
        columns: String::from("[]"),
        sort: String::from("[]"),
        filter: None,
        preview: String::new(),
    });
    if let Some(columns) = &looked.columns {
        state.columns = kept(columns, MAX_VIEW_BYTES);
    }
    state
}

/// What [`state_of`] wrote. What is not known takes its default.
pub(super) fn outlook_of(state: &ViewState) -> Outlook {
    read_view(Some(&view_joined(state.clone()))).0
}

/// The view that was noted for a tab last, and what it was made of: a view can be large, and it is
/// read and written again only when something of it changed.
struct NotedView {
    noted: Option<Arc<str>>,
    looked: Arc<Outlook>,
    stood: Stood,
}

/// A query that is on its way from the history, for a restored tab or one that took its place.
struct Coming {
    /// Where it ran: the tab may show the same place of another connection or database by now.
    ran_at: Spot,
    entry: u64,
    looked: Arc<Outlook>,
    stood: Stood,
    fetch: Fetch,
    /// How often the history did not give it.
    refused: u8,
    /// Its connection leads elsewhere by now than where it ran.
    elsewhere: bool,
}

/// Where reading an entry of the history stands.
enum Fetch {
    Runs(Invocation<query_history::GetOutput>),
    /// It is asked for again once this is over.
    Pauses(Wait),
    /// It was refused a few times, the last time with this code.
    Stopped(&'static str),
}

impl Coming {
    fn of(engine: &Invoker, ran_at: Spot, entry: u64, looked: Arc<Outlook>, stood: Stood) -> Self {
        Self {
            ran_at,
            entry,
            looked,
            stood,
            fetch: Self::fetch(engine, entry),
            refused: 0,
            elsewhere: false,
        }
    }

    fn fetch(engine: &Invoker, entry: u64) -> Fetch {
        Fetch::Runs(engine.call::<query_history::Get>(query_history::EntryParams { entry }))
    }

    /// What became of it, once that is known: the entry, or none when the history does not hold
    /// it. An error that may pass says neither, and it is asked for a few times.
    fn follow(
        &mut self,
        engine: &Invoker,
        timing: Timing<'_>,
    ) -> Option<Option<query_history::GetOutput>> {
        if let Fetch::Pauses(wait) = &mut self.fetch
            && wait.is_over(timing)
        {
            self.fetch = Self::fetch(engine, self.entry);
        }
        let Fetch::Runs(running) = &mut self.fetch else {
            return None;
        };
        let error = match ended(running)? {
            Ok(got) => return Some(Some(got)),
            Err(error) if error.code() == query_history::NOT_FOUND => return Some(None),
            Err(error) => error,
        };
        self.refused = self.refused.saturating_add(1);
        self.fetch = if self.refused < SESSION_TRIES {
            let mut wait = Wait::Begins(SESSION_PAUSE);
            // The time begins now.
            let _ = wait.is_over(timing);
            Fetch::Pauses(wait)
        } else {
            Fetch::Stopped(error.code().as_str())
        };
        None
    }

    /// The same, asked for once more on this device.
    fn again(&self, engine: &Invoker) -> Self {
        let ran_at = self.ran_at.clone();
        let looked = Arc::clone(&self.looked);
        Self {
            elsewhere: self.elsewhere,
            ..Self::of(engine, ran_at, self.entry, looked, self.stood)
        }
    }
}

/// See the module documentation.
#[derive(Default)]
pub(super) struct Remembered {
    views: HashMap<TabId, NotedView>,
    coming: HashMap<(TabId, Spot), Coming>,
    returned: HashMap<(TabId, Spot), Returned>,
    /// Where tabs were scrolled to that hold nothing now, until what they show is there again.
    scrolled: HashMap<(TabId, Spot), Scrolled>,
    /// How such a tab showed a document.
    sections: HashMap<(TabId, Spot), Unfolded>,
}

impl Remembered {
    /// Drops what no tab stands for any more.
    pub(super) fn let_go(&mut self, workspace: &Workspace) {
        self.scrolled
            .retain(|(tab, spot), _| is_kept_for(workspace, *tab, spot));
        self.sections
            .retain(|(tab, spot), _| is_kept_for(workspace, *tab, spot));
        self.coming
            .retain(|(tab, spot), _| is_kept_for(workspace, *tab, spot));
        self.returned
            .retain(|(tab, spot), _| is_kept_for(workspace, *tab, spot));
    }

    /// Whether the query that `tab` has at `spot` is known by its entry of the history alone: it is
    /// still on its way, or could not be read.
    pub(super) fn is_awaited(&self, tab: TabId, spot: &Spot) -> bool {
        self.coming.contains_key(&(tab, spot.clone()))
    }

    /// Whether it is still on its way.
    pub(super) fn is_coming(&self, tab: TabId, spot: &Spot) -> bool {
        let coming = self.coming.get(&(tab, spot.clone()));
        coming.is_some_and(|coming| !matches!(coming.fetch, Fetch::Stopped(_)))
    }

    /// The user loads `tab` without its query, which could not be read. How it looked there.
    pub(super) fn give_up(&mut self, tab: TabId, spot: &Spot) -> Option<Arc<Outlook>> {
        let coming = self.coming.remove(&(tab, spot.clone()))?;
        Some(without_rows(&coming.looked))
    }

    /// Asks once more for the query of `tab` that could not be read.
    pub(super) fn ask_again(&mut self, engine: &Invoker, tab: TabId, spot: &Spot) {
        if let Some(coming) = self.coming.get_mut(&(tab, spot.clone()))
            && matches!(coming.fetch, Fetch::Stopped(_))
        {
            *coming = coming.again(engine);
        }
    }

    /// Notes what `tab` showed of a document that it lets go of.
    pub(super) fn leaves_document(&mut self, tab: TabId, document: &Document) {
        self.sections
            .insert((tab, document.spot().clone()), Unfolded::of(document));
    }

    /// How `tab` showed the document at `spot` last, once.
    pub(super) fn take_section(&mut self, tab: TabId, spot: &Spot) -> Option<Unfolded> {
        self.sections.remove(&(tab, spot.clone()))
    }

    /// What `tab` shows at `spot` next is not what it was scrolled in.
    pub(super) fn forget_scrolled(&mut self, tab: TabId, spot: &Spot) {
        self.scrolled.remove(&(tab, spot.clone()));
    }

    /// The connection `id` leads elsewhere now. Its documents are others, and a query that is still
    /// on its way comes as one of another place.
    pub(super) fn leads_elsewhere(&mut self, id: &str) {
        self.scrolled.retain(|(_, spot), _| spot.connection != id);
        self.sections.retain(|(_, spot), _| spot.connection != id);
        for coming in self.coming.values_mut() {
            coming.elsewhere |= coming.ran_at.connection == id;
        }
    }

    /// The tab was loaded: what was said of its query was read.
    pub(super) fn was_loaded(&mut self, tab: TabId) {
        self.returned.retain(|(of, _), _| *of != tab);
    }
}

/// Whether what is kept of `spot` for `tab` can be shown again: the tab shows it or can go back or
/// forward to it, or was closed there and can be reopened (UX-023, UX-308).
pub(super) fn is_kept_for(workspace: &Workspace, tab: TabId, spot: &Spot) -> bool {
    let shows = |place| Spot::of(place).as_ref() == Some(spot);
    let mut closed = workspace.closed().iter().filter(|it| it.tab == tab);
    closed.any(|closed| shows(&closed.visit.place))
        || workspace
            .tab(tab)
            .is_some_and(|tab| tab.visits().any(|visit| shows(&visit.place)))
}

fn is_of(run: &EntryView, spot: &Spot) -> bool {
    run.connection == spot.connection && run.database == spot.database
}

/// Whether `query` with `answers` reads the collection at `spot` and nothing else.
fn reads(query: &Query, spot: &Spot, answers: &Answers) -> bool {
    elsewhere(query, spot).is_none()
        && (!asks_where(query) || place_of(query, spot, answers).as_ref() == Some(spot))
}

/// `looked` without the order and the columns, which were those of the rows of its query.
fn without_rows(looked: &Outlook) -> Arc<Outlook> {
    Arc::new(Outlook {
        sort: Vec::new(),
        columns: None,
        saved: None,
        view: looked.view,
        as_table: looked.as_table,
        previews: looked.previews,
        section: looked.section,
        panels: Arc::clone(&looked.panels),
    })
}

/// Notes the `entry` of its query and its view in `tab`, when they are not there already.
fn note_view(
    workspace: &mut Workspace,
    views: &mut HashMap<TabId, NotedView>,
    tab: TabId,
    entry: Option<u64>,
    looked: Arc<Outlook>,
    stood: Stood,
) {
    let Some(present) = workspace.tab(tab).map(|tab| &tab.visit().detail) else {
        return;
    };
    let same = views.get(&tab).is_some_and(|last| {
        last.stood == stood && last.looked == looked && last.noted == present.view
    });
    let saved_view = looked.saved.as_deref().map(str::to_owned);
    let view = if same {
        present.view.clone()
    } else {
        let noted = view_noted(present.view.as_ref(), &looked, stood);
        let last = NotedView {
            noted: noted.clone(),
            looked,
            stood,
        };
        views.insert(tab, last);
        noted
    };
    if present.query != entry || present.view != view || present.saved_view != saved_view {
        let detail = Detail {
            query: entry,
            view,
            saved_view,
            ..present.clone()
        };
        workspace.set_detail(tab, detail);
    }
}

impl Firestore {
    /// What there is to say of the query of a restored tab.
    #[must_use]
    pub fn returned(&self, tab: TabId, spot: &Spot) -> Option<Returned> {
        let of = (tab, spot.clone());
        if let Some(coming) = self.remembered.coming.get(&of) {
            return Some(match coming.fetch {
                Fetch::Stopped(code) => Returned::Unread(code),
                _ => Returned::Reading,
            });
        }
        self.remembered.returned.get(&of).copied()
    }

    /// What `tab` keeps of the collection at `spot`, whether it is loaded or not.
    fn kept_of(&self, tab: TabId, spot: &Spot) -> Option<Kept> {
        match self.tabs.get(&tab) {
            Some(Content::Collection(collection)) if collection.spot() == spot => {
                collection.leave()
            }
            _ => self.kept.get(&(tab, spot.clone())).cloned(),
        }
    }

    /// The page size of `tab`, when it has one of its own (FS-009).
    #[must_use]
    pub fn page_size(&self, tab: TabId) -> Option<u32> {
        self.sizes.get(&tab).copied()
    }

    /// Gives `tab` a page size of its own for what it reads from now on, or has it follow the
    /// setting. Whether it is one that a page can have; nothing changes when it is not.
    pub(in crate::app::front) fn set_page_size(&mut self, tab: TabId, size: Option<u32>) -> bool {
        if size.is_some_and(|size| !PAGE_SIZES.contains(&size)) {
            return false;
        }
        if self.page_size(tab) != size {
            let sizes = Rc::make_mut(&mut self.sizes);
            match size {
                Some(size) => sizes.insert(tab, size),
                None => sizes.remove(&tab),
            };
        }
        true
    }

    /// Notes that `tab`, which does not hold what is at `spot` any more, was scrolled to `at`.
    pub fn left_scrolled(&mut self, tab: TabId, spot: Spot, at: Scrolled) {
        self.remembered.scrolled.insert((tab, spot), at);
    }

    /// Where `tab` is to be scrolled to, once: when what it shows was read again as far as it is
    /// read at first.
    pub fn take_scrolled(&mut self, tab: TabId, spot: &Spot) -> Option<Scrolled> {
        let there = match self.tabs.get(&tab) {
            Some(Content::Collection(it)) => it.is_read() && !it.is_loading(),
            Some(Content::Document(it)) => it.row().is_some() && !it.is_loading(),
            None => self
                .listed(spot)
                .is_some_and(|it| it.is_read() && !it.is_loading()),
        };
        there
            .then(|| self.remembered.scrolled.remove(&(tab, spot.clone())))
            .flatten()
    }

    /// Gives `to`, which shows the same place, the query and the view of `from`: a duplicate, or
    /// a tab that is opened again, which comes back to where `from` was scrolled to as well. What is still on its way for `from` comes for `to` as well.
    pub(in crate::app::front) fn hand_on(
        &mut self,
        engine: &Invoker,
        from: TabId,
        to: TabId,
        spot: &Spot,
    ) {
        let size = self.page_size(from);
        let _ = self.set_page_size(to, size);
        let (from, to) = ((from, spot.clone()), (to, spot.clone()));
        if let Some(kept) = self.kept_of(from.0, spot) {
            self.kept.insert(to.clone(), kept);
        }
        if let Some(at) = self.remembered.scrolled.get(&from).copied() {
            self.remembered.scrolled.insert(to.clone(), at);
        }
        let section = match self.tabs.get(&from.0) {
            Some(Content::Document(it)) if it.spot() == spot => Some(Unfolded::of(it)),
            _ => self.remembered.sections.get(&from).cloned(),
        };
        if let Some(section) = section {
            self.remembered.sections.insert(to.clone(), section);
        }
        if let Some(coming) = self.remembered.coming.get(&from) {
            let coming = coming.again(engine);
            self.remembered.coming.insert(to.clone(), coming);
        }
        if let Some(returned) = self.remembered.returned.get(&from).copied() {
            self.remembered.returned.insert(to, returned);
        }
    }

    /// `tab` shows `to` in place of `from`, in another database or connection, whose project is
    /// `project`. What was read goes, and what is on its way for it reaches nothing (UX-309).
    pub(in crate::app::front) fn moved(
        &mut self,
        tab: TabId,
        from: &Spot,
        to: &Spot,
        project: &str,
    ) {
        let kept = self.kept_of(tab, from);
        self.tabs.remove(&tab);
        let returned = self.returned(tab, from);
        self.remembered.was_loaded(tab);
        let to_key = (tab, to.clone());
        let coming = self.remembered.coming.remove(&(tab, from.clone()));
        // It may have shown `to` before, with another query and another view.
        self.kept.remove(&to_key);
        self.remembered.coming.remove(&to_key);
        self.remembered.scrolled.remove(&to_key);
        if let Some(coming) = coming {
            self.remembered.coming.insert(to_key, coming);
        } else if let Some(returned) = returned {
            self.remembered.returned.insert(to_key, returned);
        }
        let this = DatabaseName::new(project, &to.database);
        if let (Some(kept), Some(this)) = (kept, this) {
            self.kept.insert((tab, to.clone()), kept.moved(to, &this));
        }
    }

    /// The query that `tab` had cannot come to `spot` with it.
    pub(in crate::app::front) fn lost_its_query(&mut self, tab: TabId, spot: Spot) {
        self.remembered.returned.insert((tab, spot), Returned::Gone);
    }

    // ----- for the next start -------------------------------------------------------------------

    /// Notes in each tab of `workspace` what the session keeps of its query and view; what this
    /// build does not know of it stays, as does all of a tab whose connection is not listed.
    /// Whether a run has still to say which entry of the history it became, which wakes the
    /// interface once it does.
    pub(in crate::app::front) fn note_details(
        &mut self,
        workspace: &mut Workspace,
        connections: &Connections,
    ) -> bool {
        self.note_page_sizes(workspace, connections);
        let tabs = workspace.tabs().into_iter();
        let tabs: Vec<(TabId, Spot)> = tabs
            .filter_map(|tab| Some((tab.id(), Spot::of(&tab.visit().place)?)))
            .filter(|(_, spot)| {
                spot.kind() == SpotKind::Collection && connections.known(&spot.connection).is_some()
            })
            .collect();
        let mut expected = self.note_results(workspace, connections);
        let mut views = std::mem::take(&mut self.remembered.views);
        views.retain(|of, _| tabs.iter().any(|(tab, _)| tab == of));
        for (tab, spot) in tabs {
            // It is known by its entry alone: it is still on its way, or could not be read.
            if let Some(coming) = self.remembered.coming.get(&(tab, spot.clone())) {
                let (entry, stood) = if coming.ran_at == spot {
                    (Some(coming.entry), coming.stood)
                } else {
                    (None, Stood::LeftBehind)
                };
                let looked = Arc::clone(&coming.looked);
                note_view(workspace, &mut views, tab, entry, looked, stood);
                continue;
            }
            let (ran, looked) = match self.tabs.get(&tab) {
                Some(Content::Collection(it)) if *it.spot() == spot => {
                    (it.ran(), Arc::new(it.outlook()))
                }
                _ => match self.kept.get(&(tab, spot.clone())) {
                    Some(kept) => (kept.ran(), Arc::clone(kept.outlook())),
                    None => Default::default(),
                },
            };
            let stands = match ran.stands {
                Standing::AsRun => Stood::AsRun,
                Standing::WithTotals => Stood::WithTotals,
                Standing::Edited => Stood::Edited,
                Standing::NeverRun => Stood::NeverRun,
            };
            let (entry, stood) = match ran.entry() {
                None => (None, stands),
                Some(Entry::NeverRan) => (None, Stood::NeverRun),
                Some(Entry::NotKept) => (None, Stood::NotKept),
                Some(Entry::Is(entry)) => (Some(entry), stands),
                Some(Entry::Expected(before)) => {
                    expected = true;
                    let known = before.map(|_| stands);
                    (before, known.unwrap_or(Stood::NotKept))
                }
            };
            let returned = self.remembered.returned.get(&(tab, spot.clone()));
            let stood = stood.or_still(returned.copied());
            note_view(workspace, &mut views, tab, entry, looked, stood);
        }
        self.remembered.views = views;
        expected
    }

    /// The same of the tabs of queries on several targets.
    fn note_results(&mut self, workspace: &mut Workspace, connections: &Connections) -> bool {
        let mut expected = false;
        let mut noted = Vec::new();
        for tab in workspace.tabs() {
            let Visit { place, detail } = tab.visit();
            if connections.known(&place.connection).is_some()
                && let Some(result) = self.results.get_mut(&tab.id())
            {
                let (now, waits) = result.noted(detail);
                expected |= waits;
                noted.extend((now != *detail).then(|| (tab.id(), now)));
            }
        }
        for (tab, detail) in noted {
            workspace.set_detail(tab, detail);
        }
        expected
    }

    fn note_page_sizes(&self, workspace: &mut Workspace, connections: &Connections) {
        let tabs = workspace.tabs().into_iter().filter_map(|tab| {
            let Visit { place, detail } = tab.visit();
            let size = self.sizes.get(&tab.id()).copied();
            let ours = Spot::of(place).is_some() || place.kind == QUERY_RESULT;
            let there = ours && connections.known(&place.connection).is_some();
            (there && size != detail.page_size).then(|| {
                let page_size = size;
                let detail = Detail {
                    page_size,
                    ..detail.clone()
                };
                (tab.id(), detail)
            })
        });
        for (tab, detail) in tabs.collect::<Vec<_>>() {
            workspace.set_detail(tab, detail);
        }
    }

    /// Begins to bring back the queries and views of the tabs of a restored `workspace` whose
    /// connection `is_there`. All of it is on this device.
    pub(in crate::app::front) fn restore(
        &mut self,
        engine: &Invoker,
        workspace: &Workspace,
        connections: &Connections,
        is_there: impl Fn(&str) -> bool,
    ) {
        for tab in workspace.tabs() {
            let detail = &tab.visit().detail;
            let place = &tab.visit().place;
            if place.kind == QUERY_RESULT && is_there(&place.connection) {
                let _ = self.set_page_size(tab.id(), detail.page_size);
            }
            let Some(spot) = Spot::of(place) else {
                continue;
            };
            if !is_there(&spot.connection) {
                continue;
            }
            // One that no build writes is not taken: the tab reads what the setting says.
            let _ = self.set_page_size(tab.id(), detail.page_size);
            if spot.kind() != SpotKind::Collection {
                continue;
            }
            let (mut looked, stood) = read_view(detail.view.as_deref());
            looked.saved = detail.saved_view.as_deref().map(Arc::from);
            let looked = Arc::new(looked);
            if let Some(entry) = detail.query {
                let coming = Coming::of(engine, spot.clone(), entry, looked, stood);
                self.remembered.coming.insert((tab.id(), spot), coming);
                continue;
            }
            let returned = match stood {
                Stood::NeverRun => Some(Returned::NeverRun),
                Stood::WithTotals => Some(Returned::WithoutTotals),
                Stood::NotKept | Stood::Edited => Some(Returned::Gone),
                Stood::LeftBehind => Some(Returned::LeftBehind),
                Stood::AsRun => None,
            };
            let of = (tab.id(), spot.clone());
            self.bring_back(connections, of, (&spot, false), None, looked, returned);
        }
    }

    fn bring_back(
        &mut self,
        connections: &Connections,
        of: (TabId, Spot),
        (ran_at, elsewhere): (&Spot, bool),
        query: Option<(u64, Query, Answers)>,
        looked: Arc<Outlook>,
        returned: Option<Returned>,
    ) {
        if let Some(returned) = returned {
            self.remembered.returned.insert(of.clone(), returned);
        }
        let this = |spot: &Spot| {
            // A query is given back while its connection cannot be read, too.
            let view = connections.known(&spot.connection)?;
            DatabaseName::new(&view.project_id, &spot.database)
        };
        let is_lost = matches!(returned, Some(Returned::Gone | Returned::LeftBehind));
        let looked = if is_lost {
            without_rows(&looked)
        } else {
            looked
        };
        let worth = query.is_some() || *looked != Outlook::default();
        if let Some(there) = this(&of.1).filter(|_| worth) {
            let kept = if of.1 == *ran_at && !elsewhere {
                Kept::restored(ran_at, &there, query, looked)
            } else {
                // It ran in the place that the tab showed before (UX-309).
                let was = this(ran_at).unwrap_or_else(|| there.clone());
                Kept::restored(ran_at, &was, query, looked).moved(&of.1, &there)
            };
            self.kept.insert(of, kept);
        }
    }

    /// Takes in the queries of restored tabs that were read, and asks again for those that a
    /// passing error kept back.
    pub(super) fn follow_restored(
        &mut self,
        engine: &Invoker,
        connections: &Connections,
        timing: Timing<'_>,
    ) {
        let mut over = Vec::new();
        self.remembered.coming.retain(|of, coming| {
            let result = coming.follow(engine, timing);
            let waits = result.is_none();
            over.extend(result.map(|got| {
                let Coming {
                    ran_at,
                    entry,
                    looked,
                    stood,
                    elsewhere,
                    ..
                } = coming;
                let place = (of.clone(), (ran_at.clone(), *elsewhere));
                (place, *entry, Arc::clone(looked), *stood, got)
            }));
            waits
        });
        for ((of, (spot, elsewhere)), entry, looked, stood, got) in over {
            let query = got.filter(|got| is_of(&got.run, &spot)).and_then(|got| {
                let mut query = read_query(got.text.as_bytes()).ok()?;
                if query.database.as_ref() == Some(&spot.database) {
                    query.database = None;
                }
                let answers = answers_of(got.answers);
                reads(&query, &spot, &answers).then_some((entry, query, answers))
            });
            let returned = match (&query, stood) {
                (None, _) => Some(Returned::Gone),
                (Some(_), Stood::Edited) => Some(Returned::AsRun),
                (Some(_), Stood::WithTotals) => Some(Returned::WithoutTotals),
                (Some(_), _) => None,
            };
            let ran_at = (&spot, elsewhere);
            self.bring_back(connections, of, ran_at, query, looked, returned);
        }
    }
}
