//! The number of documents of a collection that the navigator names, counted by the server when the
//! user asks for it (FS-010). No document is read and nothing is recorded in the query history.

use std::collections::{HashMap, HashSet};

use firecraft_model::firestore::DatabaseName;
use firecraft_model::firestore::query::{Aggregation, AggregationFunction, Answers, Query};

use super::query::check::collection_at;
use super::query::totals::Totals;
use super::running::Reader;
use super::spot::Spot;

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
}

impl Counts {
    /// Counts the documents of the collection at `spot` of the database `this`.
    pub(super) fn ask(&mut self, engine: &Reader, spot: Spot, this: DatabaseName) {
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
    }

    pub(super) fn retain(&mut self, stays: impl Fn(&Spot) -> bool) {
        self.all.retain(|spot, _| stays(spot));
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
        self.ended.extend(over);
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
