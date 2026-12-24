//! What a tab keeps of its query and its view beyond the documents: for a duplicate, for a tab
//! that is reopened or shows another connection, and for the next start of the app (UX-021,
//! UX-022, UX-024, UX-308, UX-309).
//!
//! The session names a query by its entry in the history, never by its text. Which entry a run
//! became is looked up on this device once it ran. What comes back from the store may be damaged
//! or of another place: a query is taken only when it reads what its tab shows.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use firecraft_engine::commands::query_history::{self, EntryView};
use firecraft_engine::commands::view_state::{MAX_VIEW_BYTES, ViewState};
use firecraft_engine::firestore::PAGE_SIZES;
use firecraft_engine::{Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_model::firestore::query::{Answers, Query, read_query};
use firecraft_model::json::{Style, Value as Json, write};

use super::collection::{DataView, Kept, Outlook, Ran};
use super::columns::{from_json, is_arranged, kept, sort_from, sort_json};
use super::document::{Document, Section};
use super::library::answers_of;
use super::query::check::{asks_where, elsewhere};
use super::query::index::{part_of, text};
use super::spot::{Spot, SpotKind};
use super::{Content, Firestore};
use crate::app::connections::Connections;
use crate::app::following::ended;
use crate::app::front::session::{view_joined, view_split};
use crate::app::workspace::model::{Detail, TabId, Visit, Workspace};
use crate::data_views::layout::ColumnLayout;
use crate::data_views::tree_nodes::NodePath;
use crate::tokens::workspace::{RUN_LOOKUPS, RUNS_LOOKED_THROUGH};
use crate::wire;

/// What there is to say of the query of a restored tab, when it is not as the user left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Returned {
    /// It is being read from the history.
    Reading,
    /// It was written and never run, so nothing kept it.
    NeverRun,
    /// Its entry of the history was cleared, has expired or cannot be used here.
    Gone,
    /// It was changed after its last run, and is as it was run.
    AsRun,
}

impl Returned {
    #[must_use]
    pub fn said(self) -> String {
        match self {
            Self::Reading => tr!("Its query is being read from the history on this device."),
            Self::NeverRun => tr!(
                "The query that was written here was never run, so it was not kept. The tab shows \
                 the whole collection."
            ),
            Self::Gone => {
                tr!("Its query is not in the history any more. The tab shows the whole collection.")
            }
            Self::AsRun => tr!(
                "Its query was changed after it ran last. It is here as it was run, without those \
                 changes."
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
    NeverRun,
    /// It ran, and no entry of the history was found for it.
    NotKept,
}

impl Stood {
    const ALL: [Self; 4] = [Self::AsRun, Self::Edited, Self::NeverRun, Self::NotKept];

    const fn name(self) -> &'static str {
        match self {
            Self::AsRun => wire!("as_run"),
            Self::Edited => wire!("edited"),
            Self::NeverRun => wire!("never_run"),
            Self::NotKept => wire!("not_kept"),
        }
    }
}

const fn name_of(view: DataView) -> &'static str {
    match view {
        DataView::Table => wire!("table"),
        DataView::Tree => wire!("tree"),
        DataView::Json => wire!("json"),
    }
}

/// `present`, a view in the form that the session keeps, with what this build knows of it as it
/// is now; none when there is nothing to keep. What a later build added stays as it is.
fn view_noted(present: Option<&str>, looked: &Outlook, stood: Stood) -> Option<String> {
    let (before, was) = read_view(present);
    if before == *looked && was == stood {
        return present.map(str::to_owned);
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
    Some(view_joined(noted))
}

/// What [`view_noted`] wrote. What is not known takes its default.
fn read_view(state: Option<&str>) -> (Outlook, Stood) {
    let Some(state) = state.and_then(view_split) else {
        return Default::default();
    };
    let view = DataView::ALL
        .into_iter()
        .find(|view| name_of(*view) == state.view_kind)
        .unwrap_or_default();
    let own = part_of(&state.preview);
    let own = |name: &str| own.as_ref().and_then(|own| text(own, name));
    let stood = Stood::ALL
        .into_iter()
        .find(|stood| own(wire!("query")) == Some(stood.name()))
        .unwrap_or_default();
    let looked = Outlook {
        view,
        as_table: own(wire!("cards")) == Some(name_of(DataView::Table)),
        sort: sort_from(&state.sort),
        columns: from_json(&state.columns).filter(is_arranged),
    };
    (looked, stood)
}

/// Which entry of the history a run became.
struct Entry {
    ran: Ran,
    state: Looked,
}

enum Looked {
    Asked(Invocation<query_history::ListOutput>, u8),
    Is(u64),
    Missing(u8),
}

/// A query that is on its way from the history, for a restored tab or one that took its place.
struct Coming {
    /// Where it ran: the tab may show the same place of another connection or database by now.
    ran_at: Spot,
    entry: u64,
    looked: Outlook,
    stood: Stood,
    fetch: Invocation<query_history::GetOutput>,
}

impl Coming {
    fn of(engine: &Invoker, ran_at: Spot, entry: u64, looked: Outlook, stood: Stood) -> Self {
        let params = query_history::EntryParams { entry };
        Self {
            ran_at,
            entry,
            looked,
            stood,
            fetch: engine.call::<query_history::Get>(params),
        }
    }

    /// The same, asked for once more on this device.
    fn again(&self, engine: &Invoker) -> Self {
        let ran_at = self.ran_at.clone();
        Self::of(engine, ran_at, self.entry, self.looked.clone(), self.stood)
    }
}

/// See the module documentation.
#[derive(Default)]
pub(super) struct Remembered {
    entries: Vec<Entry>,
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

    /// Whether the query that `tab` has at `spot` is still on its way.
    pub(super) fn is_coming(&self, tab: TabId, spot: &Spot) -> bool {
        self.coming.contains_key(&(tab, spot.clone()))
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

/// Whether `query` reads the collection at `spot` and nothing else.
fn reads(query: &Query, spot: &Spot) -> bool {
    elsewhere(query, spot).is_none() && !asks_where(query)
}

impl Firestore {
    /// What there is to say of the query of a restored tab.
    #[must_use]
    pub fn returned(&self, tab: TabId, spot: &Spot) -> Option<Returned> {
        if self.remembered.is_coming(tab, spot) {
            return Some(Returned::Reading);
        }
        let of = (tab, spot.clone());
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
        if let Some(coming) = self.remembered.coming.remove(&(tab, from.clone())) {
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
    /// `again`
    /// looks once more for runs that were not in the history yet. Whether something is still
    /// looked for, so that it is worth another look later.
    pub(in crate::app::front) fn note_details(
        &mut self,
        engine: &Invoker,
        workspace: &mut Workspace,
        connections: &Connections,
        again: bool,
    ) -> bool {
        self.note_page_sizes(workspace, connections);
        let tabs = workspace.tabs().into_iter();
        let tabs: Vec<(TabId, Spot)> = tabs
            .filter_map(|tab| Some((tab.id(), Spot::of(&tab.visit().place)?)))
            .filter(|(tab, spot)| {
                spot.kind() == SpotKind::Collection
                    && connections.get(&spot.connection).is_some()
                    && !self.remembered.is_coming(*tab, spot)
            })
            .collect();
        let mut entries = std::mem::take(&mut self.remembered.entries);
        let mut used = Vec::new();
        for (tab, spot) in tabs {
            let (ran, looked) = match self.tabs.get(&tab) {
                Some(Content::Collection(it)) if *it.spot() == spot => (it.ran(), it.outlook()),
                _ => match self.kept.get(&(tab, spot.clone())) {
                    Some(kept) => (kept.ran(), kept.outlook().clone()),
                    None => Default::default(),
                },
            };
            let entry = ran
                .is_query()
                .then(|| look_for(&mut entries, engine, &ran, &spot, again))
                .flatten();
            let stood = match (ran.is_query(), entry, ran.edited) {
                (false, _, false) | (true, Some(_), false) => Stood::AsRun,
                (true, Some(_), true) => Stood::Edited,
                (true, None, _) => Stood::NotKept,
                (false, _, true) => Stood::NeverRun,
            };
            let present = workspace.tab(tab).map(|tab| tab.visit().detail.clone());
            let present = present.unwrap_or_default();
            let detail = Detail {
                query: entry,
                view: view_noted(present.view.as_deref(), &looked, stood),
                ..present
            };
            workspace.set_detail(tab, detail);
            used.push(ran);
        }
        entries.retain(|entry| used.iter().any(|ran| ran.is_run_of(&entry.ran)));
        let waits = entries.iter().any(|entry| match entry.state {
            Looked::Asked(..) => true,
            Looked::Missing(tries) => tries < RUN_LOOKUPS,
            Looked::Is(_) => false,
        });
        self.remembered.entries = entries;
        waits
    }

    fn note_page_sizes(&self, workspace: &mut Workspace, connections: &Connections) {
        let tabs = workspace.tabs().into_iter().filter_map(|tab| {
            let Visit { place, detail } = tab.visit();
            let size = self.sizes.get(&tab.id()).copied();
            let there = Spot::of(place).is_some() && connections.get(&place.connection).is_some();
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
            let Some(spot) = Spot::of(&tab.visit().place) else {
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
            let (looked, stood) = read_view(detail.view.as_deref());
            if let Some(entry) = detail.query {
                let coming = Coming::of(engine, spot.clone(), entry, looked, stood);
                self.remembered.coming.insert((tab.id(), spot), coming);
                continue;
            }
            let returned = match stood {
                Stood::NeverRun => Some(Returned::NeverRun),
                Stood::NotKept | Stood::Edited => Some(Returned::Gone),
                Stood::AsRun => None,
            };
            let of = (tab.id(), spot.clone());
            self.bring_back(connections, of, &spot, None, looked, returned);
        }
    }

    fn bring_back(
        &mut self,
        connections: &Connections,
        of: (TabId, Spot),
        ran_at: &Spot,
        query: Option<(Query, Answers)>,
        looked: Outlook,
        returned: Option<Returned>,
    ) {
        if let Some(returned) = returned {
            self.remembered.returned.insert(of.clone(), returned);
        }
        let this = |spot: &Spot| {
            let view = connections.get(&spot.connection)?;
            DatabaseName::new(&view.project_id, &spot.database)
        };
        let looked = if returned == Some(Returned::Gone) {
            // The order and the columns were those of the rows of the query.
            Outlook {
                sort: Vec::new(),
                columns: None,
                ..looked
            }
        } else {
            looked
        };
        let worth = query.is_some() || looked != Outlook::default();
        if let Some(there) = this(&of.1).filter(|_| worth) {
            let kept = if of.1 == *ran_at {
                Kept::restored(ran_at, &there, query, looked)
            } else {
                // It ran in the place that the tab showed before (UX-309).
                let was = this(ran_at).unwrap_or_else(|| there.clone());
                Kept::restored(ran_at, &was, query, looked).moved(&of.1, &there)
            };
            self.kept.insert(of, kept);
        }
    }

    /// Takes in the queries of restored tabs that were read.
    pub(super) fn follow_restored(&mut self, connections: &Connections) {
        let mut over = Vec::new();
        self.remembered.coming.retain(|of, coming| {
            let result = ended(&mut coming.fetch);
            let waits = result.is_none();
            over.extend(result.map(|result| {
                let Coming {
                    ran_at,
                    entry,
                    looked,
                    stood,
                    ..
                } = coming;
                let place = (of.clone(), ran_at.clone());
                (place, *entry, looked.clone(), *stood, result.ok())
            }));
            waits
        });
        for ((of, spot), entry, looked, stood, got) in over {
            let query = got.filter(|got| is_of(&got.run, &spot)).and_then(|got| {
                let mut query = read_query(got.text.as_bytes()).ok()?;
                if query.database.as_ref() == Some(&spot.database) {
                    query.database = None;
                }
                reads(&query, &spot).then(|| (query, answers_of(got.answers)))
            });
            let returned = match (&query, stood) {
                (None, _) => Some(Returned::Gone),
                (Some(_), Stood::Edited) => Some(Returned::AsRun),
                (Some(_), _) => None,
            };
            let moved = of.1 != spot;
            self.bring_back(connections, of.clone(), &spot, query, looked, returned);
            // In another place it is another query, which has not run there.
            if !moved
                && let Some(ran) = self.kept.get(&of).map(Kept::ran)
                && ran.is_query()
            {
                let state = Looked::Is(entry);
                self.remembered.entries.push(Entry { ran, state });
            }
        }
    }
}

/// The entry of the history that `ran` became, once it was found.
fn look_for(
    entries: &mut Vec<Entry>,
    engine: &Invoker,
    ran: &Ran,
    spot: &Spot,
    again: bool,
) -> Option<u64> {
    let ask = || {
        engine.call::<query_history::List>(query_history::ListParams {
            connection: Some(spot.connection.clone()),
            database: Some(spot.database.clone()),
            limit: Some(RUNS_LOOKED_THROUGH),
            ..Default::default()
        })
    };
    let known = entries.iter().position(|it| it.ran.is_run_of(ran));
    let entry = match known.and_then(|at| entries.get_mut(at)) {
        Some(entry) => entry,
        None => {
            entries.push(Entry {
                ran: ran.clone(),
                state: Looked::Asked(ask(), 1),
            });
            entries.last_mut()?
        }
    };
    if let Looked::Asked(asked, tries) = &mut entry.state
        && let Some(result) = ended(asked)
    {
        let runs = result.map(|page| page.entries).unwrap_or_default();
        // The newest of them is the one that was run last.
        let found = runs.into_iter().find(|run| {
            let query = run.text.as_ref();
            let query = query.and_then(|text| read_query(text.as_bytes()).ok());
            query.is_some_and(|query| ran.is(&query))
        });
        entry.state = found.map_or(Looked::Missing(*tries), |run| Looked::Is(run.entry));
    }
    if again
        && let Looked::Missing(tries) = entry.state
        && tries < RUN_LOOKUPS
    {
        entry.state = Looked::Asked(ask(), tries.saturating_add(1));
    }
    match entry.state {
        Looked::Is(entry) => Some(entry),
        _ => None,
    }
}
