//! The tabs of queries that run on several targets, among the others of Firestore.

use firecraft_engine::Invoker;
use firecraft_engine::commands::saved_queries::DatabaseView;
use firecraft_engine::connections::view::{ConnectionView, ResourceKindName};
use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_model::firestore::query::{Answers, Query};

use super::choosing::Choosing;
use super::{QUERY_RESULT, Several};
use crate::app::connections::Connections;
use crate::app::front::firestore::asking::{Asking, Then, ids_in, place_of};
use crate::app::front::firestore::away::nothing_done;
use crate::app::front::firestore::collection::{Answered, Collection};
use crate::app::front::firestore::remember::Scrolled;
use crate::app::front::firestore::running::Reader;
use crate::app::front::firestore::spot::Spot;
use crate::app::front::firestore::{Asker, Firestore, Reading, words};
use crate::app::workspace::model::{Tab, TabId, Visit, Workspace};

impl Firestore {
    /// The result that `tab` shows of a query on several targets.
    #[must_use]
    pub fn several(&self, tab: TabId) -> Option<&Several> {
        self.results.get(&tab)
    }

    /// To change its local filter, which the saved tabs do not keep.
    pub fn several_mut(&mut self, tab: TabId) -> Option<&mut Several> {
        self.results.get_mut(&tab)
    }

    /// Notes where the result in `tab` was scrolled to when it let go of what it had read.
    pub fn result_left_scrolled(&mut self, tab: TabId, at: Scrolled) {
        if let Some(result) = self.results.get_mut(&tab) {
            result.left_scrolled(at);
        }
    }

    /// Where the result in `tab` is to be scrolled to, once its targets were read again.
    pub fn take_result_scrolled(&mut self, tab: TabId) -> Option<Scrolled> {
        self.results.get_mut(&tab)?.take_scrolled()
    }

    /// The databases that `view` is known to have: its default one, those that were added by hand
    /// or marked, and those that were listed and open (CON-111).
    #[must_use]
    pub fn known_databases(&self, view: &ConnectionView) -> Vec<String> {
        let mut all = vec![view.default_database.clone()];
        let resources = view.resources.iter();
        let ours = resources.filter(|it| it.kind == ResourceKindName::FirestoreDatabase);
        all.extend(ours.map(|it| it.name.clone()));
        if let Some(databases) = self.databases(&view.id) {
            for database in databases.all() {
                if words::shut(database).is_some() {
                    all.retain(|id| *id != database.id);
                } else {
                    all.push(database.id.clone());
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        all.retain(|id| seen.insert(id.clone()));
        all
    }

    /// Takes the tabs of `workspace` that show such a result, and lets go of what no tab shows.
    pub(in super::super) fn let_go_of_results(&mut self, workspace: &Workspace) {
        for tab in workspace.tabs() {
            if tab.visit().place.kind == QUERY_RESULT {
                let result = self.results.entry(tab.id());
                let result = result.or_insert_with(|| Several::restored(&tab.visit().detail));
                if !tab.loaded() {
                    result.put_away();
                }
            }
        }
        self.results.retain(|tab, result| {
            if workspace.tab(*tab).is_some() {
                return true;
            }
            // One that was closed can be opened again, and reads its targets then.
            result.put_away();
            workspace.closed().iter().any(|closed| closed.tab == *tab)
        });
    }

    /// The connection `id` was removed: nothing that names it is kept for the next start.
    pub(in crate::app::front) fn connection_went(&mut self, id: &str) {
        for result in self.results.values_mut() {
            result.connection_went(id);
        }
    }

    /// The connection `id` was removed: a tab that was named after its first target goes on as one
    /// of the next that is left, so that what was read of the others stays (CON-136).
    pub(in crate::app::front) fn rehome_results(
        &self,
        id: &str,
        workspace: &mut Workspace,
        connections: &Connections,
    ) {
        for (tab, result) in &self.results {
            let is_of = |tab: &Tab| tab.visit().place.connection == id;
            if workspace.tab(*tab).is_some_and(is_of)
                && let Some(place) = result.place_without(id, connections)
            {
                workspace.rehome(*tab, place);
            }
        }
    }

    /// Asks anew before the large reads that are not what they were asked as. `size` is how many
    /// documents a page has where the tab says nothing else.
    pub(in crate::app::front) fn ask_results_anew(&mut self, connections: &Connections, size: u32) {
        for (tab, result) in &mut self.results {
            let own = self.sizes.get(tab).copied();
            result.ask_anew(connections, own.unwrap_or(size));
        }
    }

    /// Takes in what arrived for them. Whether a request ended.
    pub(in super::super) fn follow_results(
        &mut self,
        reader: &Reader,
        connections: &Connections,
    ) -> bool {
        let mut ended = false;
        for (tab, result) in &mut self.results {
            if result.follow(&reader.in_tab(*tab), connections) {
                ended = true;
                for line in result.lines() {
                    self.library.ran(&line.goal.connection, &line.goal.database);
                }
            }
        }
        ended
    }

    /// `to` shows the same query on the same targets as `from`, and has read nothing.
    pub(in crate::app::front) fn hand_on_result(&mut self, from: TabId, to: TabId) {
        if let Some(result) = self.results.get(&from).map(Several::copied) {
            let size = self.page_size(from);
            let _ = self.set_page_size(to, size);
            self.results.insert(to, result);
        }
    }

    /// Does what was asked of such a tab. None when it is not about one.
    pub(in super::super) fn perform_on_results(
        &mut self,
        reading: &Reading,
        (engine, invoker): (&Reader, &Invoker),
        workspace: &mut Workspace,
        connections: &Connections,
    ) -> Option<bool> {
        let (tab, again) = match reading {
            Reading::ChooseTargets(tab) => {
                self.begin_targets(*tab, connections);
                return Some(false);
            }
            Reading::RunOnTargets(false) => {
                self.choosing = None;
                return Some(false);
            }
            Reading::RunOnTargets(true) => {
                return Some(self.run_on_targets(engine, workspace, connections));
            }
            Reading::MoreOf(tab, at) | Reading::ReadTarget(tab, at) => {
                let reader = engine.in_tab(*tab);
                let result = self.results.get_mut(tab)?;
                if matches!(reading, Reading::MoreOf(..)) && !result.begins_anew(*at) {
                    result.more(&reader, *at);
                } else if let Some(why) = result.why_not_alone() {
                    return Some(self.refuses(Some(nothing_done(&why))));
                } else {
                    result.read_alone(&reader, connections, *at);
                }
                return Some(false);
            }
            Reading::StartAfter(tab, line, document) => {
                return Some(self.start_after(*tab, *line, document, workspace, connections));
            }
            Reading::Load(tab) => (*tab, true),
            Reading::CountShown(tab)
            | Reading::Calculate(tab)
            | Reading::CalculateAgain(tab)
            | Reading::StopCalculating(tab)
            | Reading::HideTotals(tab)
            | Reading::Clear(tab)
            | Reading::Refresh(tab)
            | Reading::Stop(tab)
            | Reading::Again(tab)
            | Reading::Answer(Asker::Tab(tab), _) => (*tab, false),
            _ => return None,
        };
        let result = self.results.get_mut(&tab)?;
        let reader = engine.in_tab(tab);
        match reading {
            Reading::CountShown(_) => result.calculate(&reader, false),
            Reading::Calculate(_) => result.calculate(&reader, true),
            Reading::CalculateAgain(_) => result.calculate_again(&reader),
            Reading::StopCalculating(_) => result.stop_totals(),
            Reading::HideTotals(_) => result.hide_totals(),
            Reading::Clear(_) => workspace.set_loaded(tab, false),
            Reading::Stop(_) => {
                result.stop();
                // Without its query there is nothing that it shows.
                if !result.is_loaded() {
                    workspace.set_loaded(tab, false);
                }
            }
            Reading::Answer(_, go_on) => result.answer(&reader, connections, *go_on),
            _ if result.is_lost() && result.asked().is_none() => {}
            _ => {
                workspace.set_loaded(tab, true);
                if result.asked().is_none() {
                    result.load(invoker);
                } else if matches!(reading, Reading::Again(_)) {
                    if let Some(why) = result.said_of().and_then(|_| result.why_not_alone()) {
                        return Some(self.refuses(Some(nothing_done(&why))));
                    }
                    result.again(&reader, connections);
                } else {
                    result.read(&reader, connections, again);
                }
            }
        }
        Some(false)
    }

    /// The query of the result in `tab` for its target `line` alone, starting just after its
    /// `document`; or why it cannot start there.
    pub fn starting_after(
        &self,
        tab: TabId,
        line: usize,
        document: &Spot,
    ) -> Result<Query, String> {
        let result = self.results.get(&tab);
        let found = result.and_then(|result| Some((result, result.found_in(line, document)?)));
        let Some((result, row)) = found else {
            return Err(tr!("The document is not loaded here any more."));
        };
        let ready = || {
            let (query, _) = result.asked()?;
            let line = result.lines().get(line)?;
            let mut query = query.clone();
            query.target = line.goal.way.target()?;
            query.database = None;
            Some((query, line.goal.spot(), line.this()?.clone()))
        };
        let Some((query, there, this)) = ready() else {
            return Err(tr!("The query of this result is not known any more."));
        };
        let edition = self.edition(&there);
        // Judged as in the tab that it is written in.
        let mut collection = Collection::new(there, this);
        collection.write_query(&query);
        collection.starting_after(document, row, edition)
    }

    fn start_after(
        &mut self,
        tab: TabId,
        line: usize,
        document: &Spot,
        workspace: &mut Workspace,
        connections: &Connections,
    ) -> bool {
        let query = match self.starting_after(tab, line, document) {
            Ok(query) => query,
            Err(why) => {
                self.refuses(Some(why));
                return false;
            }
        };
        let result = self.results.get(&tab);
        let there = result.and_then(|it| Some(it.lines().get(line)?.goal.spot()));
        let answers = result.and_then(|it| Some(it.asked()?.1.clone()));
        let Some(there) = there else {
            return false;
        };
        let view = match connections.view(&there.connection) {
            Ok(view) => view,
            Err(why) => return self.refuses(Some(nothing_done(&why))),
        };
        let written = self.write_in(
            workspace,
            None,
            there,
            &query,
            answers,
            None,
            &view.project_id,
        );
        written.is_some()
    }

    /// Asks where the query that is written in `tab` runs: once it is answered, when it asks for
    /// something itself (FS-208).
    fn begin_targets(&mut self, tab: TabId, connections: &Connections) {
        let edition = self.edition_in(tab);
        let Some(collection) = self.collection(tab) else {
            return;
        };
        let checked = collection.builder.checked(edition);
        let Some(query) = checked.runnable().cloned() else {
            return;
        };
        let mut at = collection.spot().clone();
        if let Some(named) = &query.database {
            at.database.clone_from(named);
        }
        let mut given = collection.answered().cloned().unwrap_or_default();
        if let Some(ids) = ids_in(&query, collection.spot()) {
            given.answers.wildcards.extend(ids.wildcards);
        }
        self.preset = None;
        self.choose_answered(query, at, given, connections);
    }

    /// Asks for what `query` needs, with what was `given` before as a start, and then where it
    /// runs. `at` is the collection that it reads now, or the database.
    pub(in super::super) fn choose_answered(
        &mut self,
        query: Query,
        at: Spot,
        given: Answered,
        connections: &Connections,
    ) {
        if !query.needs_answers() {
            match place_of(&query, &at, &Answers::default()) {
                Some(at) => self.choose(query, Answers::default(), &at, connections),
                None => self.refuses_targets(),
            }
            return;
        }
        let edition = self.edition(&at);
        let project = match connections.view(&at.connection) {
            Ok(view) => &view.project_id,
            Err(why) => {
                self.refuses(Some(nothing_done(&why)));
                return;
            }
        };
        let this = DatabaseName::new(project, &at.database);
        if let Some(this) = this {
            self.questions = self.questions.wrapping_add(1);
            let number = self.questions;
            let asking = Asking::new(Then::Choose, query, at, this, edition, &given, number);
            self.asking = Some(asking);
        }
    }

    /// Opens the question where `query`, which reads `at`, runs.
    pub(in super::super) fn choose(
        &mut self,
        query: Query,
        answers: Answers,
        at: &Spot,
        connections: &Connections,
    ) {
        self.questions = self.questions.wrapping_add(1);
        let scope: Option<Vec<DatabaseView>> = self.preset.take();
        self.choosing = Choosing::new(
            (query, answers),
            at,
            scope.as_deref(),
            connections,
            |view| self.known_databases(view),
            self.questions,
        );
        if self.choosing.is_none() {
            self.refuses_targets();
        }
    }

    fn refuses_targets(&mut self) {
        self.refuses(Some(tr!(
            "The query was not run: what it reads cannot be a collection of a database."
        )));
    }

    /// Runs what was chosen, in a tab of its own.
    fn run_on_targets(
        &mut self,
        engine: &Reader,
        workspace: &mut Workspace,
        connections: &Connections,
    ) -> bool {
        if self
            .choosing
            .as_ref()
            .is_none_or(|choosing| choosing.refusal().is_some())
        {
            return false;
        }
        let Some((query, answers, goals)) = self.choosing.take().and_then(Choosing::settle) else {
            return false;
        };
        let Some(mut result) = Several::new(&query, answers, goals) else {
            return false;
        };
        let Some(place) = result.place() else {
            return false;
        };
        let (tab, _) = workspace.open(Visit::at(place), true);
        workspace.set_loaded(tab, true);
        result.read(&engine.in_tab(tab), connections, true);
        self.results.insert(tab, result);
        true
    }
}
