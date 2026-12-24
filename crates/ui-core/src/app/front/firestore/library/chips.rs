//! The saved queries that fit the collection of a tab, for the chips over its results (FS-213).

use firecraft_engine::commands::saved_queries::{
    QueryView, SavedQueryView, ScopeView, edition_name,
};
use firecraft_engine::connections::view::{ConnectionState, ConnectionView};
use firecraft_i18n::tr;
use firecraft_model::firestore::Edition;
use firecraft_model::firestore::query::ParentSegment;

use super::super::spot::Spot;
use super::Library;
use crate::app::connections;
use crate::app::view::Load;
use crate::wire;

/// A saved query that fits a collection.
#[derive(Clone, PartialEq, Eq)]
pub struct Chip {
    pub id: String,
    pub name: String,
    /// Why it cannot run on this collection.
    pub why_not: Option<String>,
}

/// The names are the user's (SEC-091).
impl std::fmt::Debug for Chip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("chip"))
            .field(wire!("runs"), &self.why_not.is_none())
            .finish_non_exhaustive()
    }
}

/// Whether `query` reads the collection at `spot`, or with `group` every collection with its ID.
fn reads(query: &QueryView, spot: &Spot, group: bool) -> bool {
    let (Some(target), Some(path)) = (&query.target, spot.path()) else {
        return false;
    };
    if target.collection_group != group {
        return false;
    }
    if group {
        // Below one document it reads another set than the tab does.
        return target.parent.is_none() && target.path == spot.id();
    }
    let mut ids = path.split('/');
    let mut given: Vec<(String, &str)> = Vec::new();
    let fits = target.path.split('/').all(|segment| {
        let Some(id) = ids.next() else {
            return false;
        };
        match ParentSegment::parse(segment) {
            Some(ParentSegment::Id(own)) => own == id,
            // One name is one ID.
            Some(ParentSegment::Wildcard(name)) => {
                let fits = given
                    .iter()
                    .all(|(other, held)| *other != name || *held == id);
                given.push((name, id));
                fits
            }
            None => false,
        }
    });
    fits && ids.next().is_none()
}

/// Whether `saved` may run in the database of `spot`.
fn is_in_scope(saved: &SavedQueryView, spot: &Spot) -> bool {
    let named = saved.query.database.as_ref();
    let same = named.is_none_or(|named| *named == spot.database);
    match &saved.scope {
        ScopeView::All => same,
        ScopeView::Connection(on) => on.id == spot.connection && same,
        ScopeView::Databases(all) => all.iter().any(|on| {
            on.unresolved.is_none()
                && on.connection == spot.connection
                && on.database == spot.database
        }),
    }
}

fn why_not(saved: &SavedQueryView, view: &ConnectionView, edition: Edition) -> Option<String> {
    if saved.query.problem.is_some() {
        return Some(tr!("This version of FireCraft cannot read it."));
    }
    if let Some(said) = connections::said(view).filter(|_| view.state != ConnectionState::Ready) {
        return Some(tr!(
            "The connection is not ready: {state}. {next}",
            state = said.state,
            next = said.next_step
        ));
    }
    if saved.databases.needs_choice {
        return Some(tr!(
            "It names another database than the one it is saved for. Edit it to choose one."
        ));
    }
    let refused = saved.query.refused_on.contains(&edition_name(edition));
    refused.then(|| tr!("It breaks a limit of this database's edition. Edit it to see which."))
}

impl Library {
    /// Counts the times that other saved queries were read.
    #[must_use]
    pub const fn saved_revision(&self) -> u64 {
        self.saved.revision
    }

    /// The saved queries that fit the collection at `spot` of `view`, or with `group` all with its
    /// ID, by folder and name.
    #[must_use]
    pub fn chips(
        &self,
        spot: &Spot,
        group: bool,
        view: &ConnectionView,
        edition: Edition,
    ) -> Vec<Chip> {
        let saved = self.saved().and_then(Load::ready);
        let saved = saved.into_iter().flat_map(|saved| &saved.queries);
        saved
            .filter(|saved| is_in_scope(saved, spot) && reads(&saved.query, spot, group))
            .map(|saved| Chip {
                id: saved.id.clone(),
                name: saved.name.clone(),
                why_not: why_not(saved, view, edition),
            })
            .collect()
    }
}
