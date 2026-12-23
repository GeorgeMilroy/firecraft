//! What a tab keeps of its query and its view beyond the documents: for a duplicate, for a tab
//! that is reopened or shows another connection, and for the next start of the app (UX-021,
//! UX-022, UX-024, UX-308, UX-309).
//!
//! The session names a query by its entry in the history, never by its text. Which entry a run
//! became is looked up on this device once it ran. What comes back from the store may be damaged
//! or of another place: a query is taken only when it reads what its tab shows.

use std::collections::HashMap;

use firecraft_engine::commands::query_history::{self, EntryView};
use firecraft_engine::commands::view_state::ViewState;
use firecraft_engine::{Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_model::firestore::query::{Answers, Query, read_query};

use super::collection::{DataView, Kept, Ran};
use super::library::answers_of;
use super::query::check::{asks_where, elsewhere};
use super::query::index::{part_of, text};
use super::spot::{Spot, SpotKind};
use super::{Content, Firestore};
use crate::app::connections::Connections;
use crate::app::following::ended;
use crate::app::front::session::{view_joined, view_split};
use crate::app::workspace::model::{Detail, TabId, Workspace};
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

/// A view in the form that the session keeps.
fn view_text((view, as_table): (DataView, bool), stood: Stood) -> String {
    let empty = || String::from("[]");
    // How cards are shown in a narrow window, and how the query stood, are this tab type's own.
    let cards = if as_table {
        name_of(DataView::Table)
    } else {
        wire!("cards")
    };
    let own = [(wire!("cards"), cards), (wire!("query"), stood.name())];
    let own = own.map(|(key, value)| format!("\"{key}\":\"{value}\""));
    view_joined(ViewState {
        view_kind: name_of(view).to_owned(),
        columns: empty(),
        sort: empty(),
        filter: None,
        preview: format!("{{{}}}", own.join(",")),
    })
}

/// What [`view_text`] wrote. What is not known takes its default.
fn read_view(state: Option<&str>) -> ((DataView, bool), Stood) {
    let Some(state) = state.and_then(view_split) else {
        return Default::default();
    };
    let view = DataView::ALL
        .into_iter()
        .find(|view| name_of(*view) == state.view_kind)
        .unwrap_or_default();
    let own = part_of(&state.preview);
    let own = |name: &str| own.as_ref().and_then(|own| text(own, name));
    let as_table = own(wire!("cards")) == Some(name_of(DataView::Table));
    let stood = Stood::ALL
        .into_iter()
        .find(|stood| own(wire!("query")) == Some(stood.name()))
        .unwrap_or_default();
    ((view, as_table), stood)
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

/// A restored tab whose query is on its way from the history.
struct Coming {
    spot: Spot,
    entry: u64,
    looks: (DataView, bool),
    stood: Stood,
    fetch: Invocation<query_history::GetOutput>,
}

/// See the module documentation.
#[derive(Default)]
pub(super) struct Remembered {
    entries: Vec<Entry>,
    coming: HashMap<TabId, Coming>,
    returned: HashMap<(TabId, Spot), Returned>,
}

impl Remembered {
    /// Drops what no tab stands for any more.
    pub(super) fn let_go(&mut self, workspace: &Workspace) {
        let shows = |tab: TabId, spot: &Spot| {
            let tab = workspace.tab(tab);
            tab.is_some_and(|tab| Spot::of(&tab.visit().place).as_ref() == Some(spot))
        };
        self.coming.retain(|tab, coming| shows(*tab, &coming.spot));
        self.returned.retain(|(tab, spot), _| shows(*tab, spot));
    }

    pub(super) fn is_coming(&self, tab: TabId) -> bool {
        self.coming.contains_key(&tab)
    }

    /// The tab was loaded: what was said of its query was read.
    pub(super) fn was_loaded(&mut self, tab: TabId) {
        self.returned.retain(|(of, _), _| *of != tab);
    }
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
        if self.remembered.is_coming(tab) {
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

    /// Gives `to`, which shows the same place, the query and the view of `from`: a duplicate, or
    /// a tab that is opened again.
    pub(in crate::app::front) fn hand_on(&mut self, from: TabId, to: TabId, spot: &Spot) {
        if let Some(kept) = self.kept_of(from, spot) {
            self.kept.insert((to, spot.clone()), kept);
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
        self.remembered.coming.remove(&tab);
        self.remembered.was_loaded(tab);
        let this = DatabaseName::new(project, &to.database);
        if let (Some(kept), Some(this)) = (kept, this) {
            self.kept.insert((tab, to.clone()), kept.moved(to, &this));
        }
    }

    // ----- for the next start -------------------------------------------------------------------

    /// Notes in each tab of `workspace` what the session keeps of its query and view. `again`
    /// looks once more for runs that were not in the history yet. Whether something is still
    /// looked for, so that it is worth another look later.
    pub(in crate::app::front) fn note_details(
        &mut self,
        engine: &Invoker,
        workspace: &mut Workspace,
        again: bool,
    ) -> bool {
        let tabs = workspace.tabs().into_iter();
        let tabs: Vec<(TabId, Spot)> = tabs
            .filter_map(|tab| Some((tab.id(), Spot::of(&tab.visit().place)?)))
            .filter(|(tab, spot)| {
                spot.kind() == SpotKind::Collection && !self.remembered.is_coming(*tab)
            })
            .collect();
        let mut entries = std::mem::take(&mut self.remembered.entries);
        let mut used = Vec::new();
        for (tab, spot) in tabs {
            let (ran, looks) = match self.tabs.get(&tab) {
                Some(Content::Collection(it)) if *it.spot() == spot => {
                    (it.ran(), (it.looks.view, it.looks.as_table))
                }
                _ => match self.kept.get(&(tab, spot.clone())) {
                    Some(kept) => (kept.ran(), kept.looks()),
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
            let view = (looks != Default::default() || stood != Stood::AsRun)
                .then(|| view_text(looks, stood));
            let detail = Detail {
                query: entry,
                view,
                ..Detail::default()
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

    /// Begins to bring back the queries and views of the tabs of a restored `workspace`. All of
    /// it is on this device.
    pub(in crate::app::front) fn restore(
        &mut self,
        engine: &Invoker,
        workspace: &Workspace,
        connections: &Connections,
    ) {
        for tab in workspace.tabs() {
            let detail = &tab.visit().detail;
            let Some(spot) = Spot::of(&tab.visit().place) else {
                continue;
            };
            if spot.kind() != SpotKind::Collection {
                continue;
            }
            let (looks, stood) = read_view(detail.view.as_deref());
            if let Some(entry) = detail.query {
                let params = query_history::EntryParams { entry };
                let coming = Coming {
                    spot,
                    entry,
                    looks,
                    stood,
                    fetch: engine.call::<query_history::Get>(params),
                };
                self.remembered.coming.insert(tab.id(), coming);
                continue;
            }
            let returned = match stood {
                Stood::NeverRun => Some(Returned::NeverRun),
                Stood::NotKept | Stood::Edited => Some(Returned::Gone),
                Stood::AsRun => None,
            };
            self.bring_back(connections, tab.id(), spot, None, looks, returned);
        }
    }

    fn bring_back(
        &mut self,
        connections: &Connections,
        tab: TabId,
        spot: Spot,
        query: Option<(Query, Answers)>,
        looks: (DataView, bool),
        returned: Option<Returned>,
    ) {
        if let Some(returned) = returned {
            let of = (tab, spot.clone());
            self.remembered.returned.insert(of, returned);
        }
        let project = connections.get(&spot.connection).map(|it| &it.project_id);
        let this = project.and_then(|project| DatabaseName::new(project, &spot.database));
        if let Some(this) = this.filter(|_| query.is_some() || looks != Default::default()) {
            let kept = Kept::restored(&spot, &this, query, looks);
            self.kept.insert((tab, spot), kept);
        }
    }

    /// Takes in the queries of restored tabs that were read.
    pub(super) fn follow_restored(&mut self, connections: &Connections) {
        let mut over = Vec::new();
        self.remembered.coming.retain(|tab, coming| {
            let result = ended(&mut coming.fetch);
            let waits = result.is_none();
            over.extend(result.map(|result| {
                let Coming {
                    spot,
                    entry,
                    looks,
                    stood,
                    ..
                } = coming;
                (*tab, spot.clone(), *entry, *looks, *stood, result.ok())
            }));
            waits
        });
        for (tab, spot, entry, looks, stood, got) in over {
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
            let of = (tab, spot.clone());
            self.bring_back(connections, tab, spot, query, looks, returned);
            if let Some(ran) = self.kept.get(&of).map(Kept::ran)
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
