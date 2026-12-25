//! The number of documents of a collection that the navigator names, counted by the server when the
//! user asks for it (FS-010), or by itself where the user turned that on (FS-202). No document is
//! read and nothing is recorded in the query history.

use std::collections::{HashMap, HashSet, VecDeque};

use firecraft_model::firestore::DatabaseName;
use firecraft_model::firestore::query::{Aggregation, AggregationFunction, Answers, Query};

use super::query::check::collection_at;
use super::query::totals::Totals;
use super::running::Reader;
use super::spot::Spot;
use crate::tokens::data::AUTOMATIC_COUNTS_AT_ONCE;

/// `query` with nothing but the count of its documents.
pub(super) fn counted(query: &Query) -> Query {
    Query {
        projection: None,
        aggregations: vec![Aggregation {
            alias: None,
            function: AggregationFunction::Count { up_to: None },
        }],
        ..query.clone()
    }
}

/// See the module documentation.
#[derive(Default)]
pub(super) struct Counts {
    all: HashMap<Spot, (Totals, DatabaseName)>,
    /// Those that ended since it was last said.
    ended: Vec<Spot>,
    /// Those that no one asked for one by one: how they ended is said at their place alone.
    automatic: HashSet<Spot>,
    /// The automatic ones that are still to be sent.
    due: VecDeque<(Spot, DatabaseName)>,
}

impl Counts {
    /// Counts the documents of the collection at `spot` of the database `this`.
    pub(super) fn ask(&mut self, engine: &Reader, spot: Spot, this: DatabaseName) {
        self.leave_out(|it| *it == spot);
        self.send(engine, spot, this);
    }

    /// Counts the documents of the collections `spots` by itself (FS-202): a few at a time, so that
    /// what the user asks for meanwhile has not to wait for all of them.
    pub(super) fn count_all(&mut self, spots: Vec<(Spot, DatabaseName)>) {
        for (spot, _) in &spots {
            self.stop(spot);
        }
        self.due.extend(spots);
    }

    /// Sends no automatic count more to the connections that `off` names, and stops those on their
    /// way.
    pub(super) fn turn_off(&mut self, off: impl Fn(&str) -> bool) {
        let (automatic, all) = (&self.automatic, &mut self.all);
        all.retain(|spot, (totals, _)| {
            !(totals.is_running() && automatic.contains(spot) && off(&spot.connection))
        });
        self.due.retain(|(spot, _)| !off(&spot.connection));
    }

    /// Sends as many of the automatic counts as may be on their way at once.
    pub(super) fn send_due(&mut self, engine: &Reader) {
        let running = |counts: &Self| {
            let mut all = counts.automatic.iter();
            let is_running = |spot: &&Spot| counts.get(spot).is_some_and(Totals::is_running);
            all.by_ref().filter(is_running).count()
        };
        while !self.due.is_empty() && running(self) < AUTOMATIC_COUNTS_AT_ONCE {
            if let Some((spot, this)) = self.due.pop_front() {
                self.automatic.insert(spot.clone());
                self.send(engine, spot, this);
            }
        }
    }

    /// No automatic count is of those that `are` says any more.
    fn leave_out(&mut self, are: impl Fn(&Spot) -> bool) {
        self.automatic.retain(|spot| !are(spot));
        self.due.retain(|(spot, _)| !are(spot));
    }

    fn send(&mut self, engine: &Reader, spot: Spot, this: DatabaseName) {
        let Some(target) = collection_at(&spot) else {
            return;
        };
        let mut totals = Totals::default();
        let query = counted(&Query::new(target));
        totals.ask(engine, &spot, query, Answers::default(), false);
        self.all.insert(spot, (totals, this));
    }

    pub(super) fn get(&self, spot: &Spot) -> Option<&Totals> {
        self.all.get(spot).map(|(totals, _)| totals)
    }

    pub(super) fn stop(&mut self, spot: &Spot) {
        self.all.remove(spot);
        self.leave_out(|it| it == spot);
    }

    pub(super) fn retain(&mut self, stays: impl Fn(&Spot) -> bool) {
        self.all.retain(|spot, _| stays(spot));
        self.leave_out(|spot| !stays(spot));
        self.ended.retain(stays);
    }

    /// Takes in what arrived. Whether a count ended.
    pub(super) fn follow(&mut self) -> bool {
        let mut over = HashSet::new();
        for (spot, (totals, this)) in &mut self.all {
            if totals.follow(this) {
                over.insert(spot.clone());
            }
        }
        let ended = !over.is_empty();
        let automatic = &self.automatic;
        let asked_for = over.into_iter().filter(|spot| !automatic.contains(spot));
        self.ended.extend(asked_for);
        ended
    }

    /// The counts that ended since this was last asked, with what came of each. One that brought
    /// nothing is let go of: the place shows no number then.
    pub(super) fn take_ended(&mut self) -> Vec<(Spot, Totals)> {
        let mut said = Vec::new();
        for spot in std::mem::take(&mut self.ended) {
            let failed = self.get(&spot).is_some_and(|it| it.halted().is_some());
            let of = if failed {
                self.all.remove(&spot).map(|(totals, _)| totals)
            } else {
                let shown = self.get(&spot).and_then(Totals::shown);
                shown.cloned().map(Totals::showing)
            };
            said.extend(of.map(|totals| (spot, totals)));
        }
        said
    }
}
