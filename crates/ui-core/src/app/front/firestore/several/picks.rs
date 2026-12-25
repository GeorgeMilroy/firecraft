//! The databases that are known on every saved connection, of which some are chosen: to run a query
//! on (FS-211), or to save one for (FS-056). Nothing is read to offer them.

use firecraft_engine::commands::saved_queries::DatabaseView;
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::firestore::queries::MAX_TARGETS;
use firecraft_i18n::tr;

use super::super::is_offered;
use crate::app::connections::{Connections, said, usable};
use crate::tokens::data::LISTED_TARGETS;
use crate::wire;

/// A database that can be read, or that a saved query names.
#[derive(Clone)]
pub struct Pick {
    /// The connection's ID.
    pub connection: String,
    pub database: String,
    /// Its project, for one whose connection is not there.
    pub project: Option<String>,
    pub chosen: bool,
    /// Why nothing can be read there (UX-083).
    pub why_not: Option<String>,
    /// What the filter looks in.
    text: String,
}

impl Pick {
    fn of(view: &ConnectionView, database: String, chosen: bool) -> Self {
        let why_not = shut(view);
        Self {
            text: format!("{} {} {database}", view.name, view.project_id).to_lowercase(),
            connection: view.id.clone(),
            chosen: chosen && why_not.is_none(),
            why_not,
            database,
            project: None,
        }
    }
}

/// Why a database of a saved query's scope is skipped when it runs.
fn unresolved(reason: &str) -> String {
    if reason == wire!("project_changed") {
        tr!("Skipped: its connection is of another project now.")
    } else {
        tr!("Skipped: its connection is not saved any more.")
    }
}

/// Why no database of `view` can be read now.
fn shut(view: &ConnectionView) -> Option<String> {
    if !is_offered(view) {
        return Some(tr!("It has no address of a Firestore emulator."));
    }
    (!usable(view))
        .then(|| said(view).map_or_else(|| tr!("This connection is not ready."), |said| said.state))
}

/// The databases to choose from. See the module documentation.
pub struct Picks {
    all: Vec<Pick>,
    /// What the user looks for among them.
    filter: String,
}

/// Counts only (SEC-091).
impl std::fmt::Debug for Picks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("picks"))
            .field(wire!("databases"), &self.all.len())
            .finish_non_exhaustive()
    }
}

impl Picks {
    /// Every database that `known` gives for a connection, with that of `at`, a connection's ID
    /// and a database, chosen and first.
    pub(in super::super) fn known(
        (connection, database): (&str, &str),
        connections: &Connections,
        known: impl Fn(&ConnectionView) -> Vec<String>,
    ) -> Self {
        let mut all: Vec<Pick> = Vec::new();
        for view in connections.listed() {
            let here = view.id == connection;
            let mut databases = known(view);
            if here && !databases.iter().any(|it| it == database) {
                databases.insert(0, database.to_owned());
            }
            all.extend(databases.into_iter().map(|it| {
                let chosen = here && it == database;
                Pick::of(view, it, chosen)
            }));
        }
        // The tab's own database is first, and then those beside it.
        all.sort_by_key(|pick| (!pick.chosen, pick.connection != connection));
        Self {
            all,
            filter: String::new(),
        }
    }

    /// None, for what offers no choice.
    pub(in super::super) const fn none() -> Self {
        Self {
            all: Vec::new(),
            filter: String::new(),
        }
    }

    /// Those of a saved query's `scope`, each chosen that can be read.
    pub(super) fn scoped(scope: &[DatabaseView], connections: &Connections) -> Self {
        let picks = scope.iter().map(|on| {
            let view = connections.get(&on.connection);
            let why_not = on
                .unresolved
                .or_else(|| view.is_none().then_some(wire!("connection_unknown")));
            let gone = why_not == Some(wire!("connection_unknown"));
            // One that only cannot be read now is not said to be gone (LOC-015).
            let away = connections.unread(&on.connection).filter(|_| gone);
            match (why_not, view) {
                (None, Some(view)) => Pick::of(view, on.database.clone(), true),
                (why_not, _) => Pick {
                    connection: on.connection.clone(),
                    database: on.database.clone(),
                    project: on.project.clone(),
                    chosen: false,
                    why_not: away
                        .map(|why| tr!("Skipped. {why}", why = why))
                        .or_else(|| why_not.map(unresolved)),
                    text: on.database.to_lowercase(),
                },
            }
        });
        Self {
            all: picks.collect(),
            filter: String::new(),
        }
    }

    /// Whether a database of the connection `id` is offered or chosen.
    pub(super) fn names(&self, id: &str) -> bool {
        self.all.iter().any(|pick| pick.connection == id)
    }

    /// Lets go of the databases of the connection `id`. Whether one of them was chosen.
    pub(in super::super) fn let_go(&mut self, id: &str) -> bool {
        let before = self.chosen().count();
        self.all.retain(|pick| pick.connection != id);
        self.chosen().count() != before
    }

    /// Those that the filter lets through, each with its number, as many as are listed at once,
    /// and how many more there are. What is chosen is always listed.
    #[must_use]
    pub fn listed(&self) -> (Vec<(usize, &Pick)>, usize) {
        let words = self.filter.to_lowercase();
        let lets =
            |pick: &Pick| pick.chosen || words.split_whitespace().all(|it| pick.text.contains(it));
        let mut all = self.all.iter().enumerate().filter(|(_, pick)| lets(pick));
        let listed: Vec<_> = all.by_ref().take(LISTED_TARGETS).collect();
        (listed, all.count())
    }

    pub fn chosen(&self) -> impl Iterator<Item = &Pick> {
        self.all.iter().filter(|pick| pick.chosen)
    }

    /// Whether there are so many databases that they are looked for by name.
    #[must_use]
    pub const fn is_long(&self) -> bool {
        self.all.len() > MAX_TARGETS
    }

    /// Takes over what the user looks for.
    pub fn look_for(&mut self, text: &str) {
        text.clone_into(&mut self.filter);
    }

    /// Chooses the database with the number `at`, or not.
    pub fn choose(&mut self, at: usize, chosen: bool) {
        if let Some(pick) = self.all.get_mut(at) {
            pick.chosen = chosen && pick.why_not.is_none();
        }
    }
}
