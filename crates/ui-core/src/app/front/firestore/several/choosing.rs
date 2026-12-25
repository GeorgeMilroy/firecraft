//! Which targets a query runs on (FS-211, FS-212): the databases that are known on every saved
//! connection, and the collections in them. Nothing is read to offer them, and what a run reads is
//! said before it is sent.

use firecraft_engine::commands::saved_queries::DatabaseView;
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::firestore::queries::MAX_TARGETS;
use firecraft_i18n::tr;
use firecraft_model::firestore::query::{Answers, ParentSegment, Query, names_documents};
use firecraft_model::firestore::{CollectionPath, check_id};

use super::super::is_offered;
use super::super::spot::Spot;
use super::goal::{Goal, Way};
use crate::app::connections::{Connections, said, usable};
use crate::data_views::value::inert;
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

/// Collections that can be read.
#[derive(Clone)]
pub struct Path {
    pub way: Way,
    pub chosen: bool,
}

/// The open question. See the module documentation.
pub struct Choosing {
    query: Query,
    answers: Answers,
    picks: Vec<Pick>,
    paths: Vec<Path>,
    /// The databases are those of a saved query's scope, and there are no others (FS-212).
    pub scoped: bool,
    /// What the user looks for among the databases.
    filter: String,
    /// Why the collection that was typed cannot be read.
    pub problem: Option<String>,
    /// What is typed is an ID, and every collection with it is meant.
    pub group: bool,
    /// A collection is typed that was not added yet.
    pending: bool,
    /// Counts the questions, so that a view takes each over anew.
    pub number: u64,
}

/// Counts only (SEC-091).
impl std::fmt::Debug for Choosing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("choosing"))
            .field(wire!("databases"), &self.picks.len())
            .field(wire!("paths"), &self.paths.len())
            .finish_non_exhaustive()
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

impl Choosing {
    /// Whether a database of the connection `id` is offered or chosen.
    pub(in super::super) fn names(&self, id: &str) -> bool {
        self.picks.iter().any(|pick| pick.connection == id)
    }

    /// Asks where `query`, which reads `at` now, runs. `known` gives the databases of a connection.
    pub(in super::super) fn new(
        (query, answers): (Query, Answers),
        at: &Spot,
        scope: Option<&[DatabaseView]>,
        connections: &Connections,
        known: impl Fn(&ConnectionView) -> Vec<String>,
        number: u64,
    ) -> Option<Self> {
        let way = if query.target.all_descendants {
            // With the IDs that were given for those that its path leaves open.
            let mut target = query.target.clone();
            for segment in &mut target.parent {
                if let ParentSegment::Wildcard(name) = segment {
                    *segment = ParentSegment::Id(answers.wildcards.get(name)?.clone());
                }
            }
            Way::of(&target)?
        } else {
            Way::Collection(at.path()?.to_owned())
        };
        way.target()?;
        let picks = scope.map_or_else(
            || {
                let mut picks: Vec<Pick> = Vec::new();
                for view in connections.listed() {
                    let here = view.id == at.connection;
                    let mut databases = known(view);
                    if here && !databases.contains(&at.database) {
                        databases.insert(0, at.database.clone());
                    }
                    picks.extend(databases.into_iter().map(|database| {
                        let chosen = here && database == at.database;
                        Pick::of(view, database, chosen)
                    }));
                }
                // The tab's own database is first, and then those beside it.
                picks.sort_by_key(|pick| (!pick.chosen, pick.connection != at.connection));
                picks
            },
            |scope| {
                let picks = scope.iter().map(|on| {
                    let view = connections.get(&on.connection);
                    let why_not = on
                        .unresolved
                        .or_else(|| view.is_none().then_some(wire!("connection_unknown")));
                    match (why_not, view) {
                        (None, Some(view)) => Pick::of(view, on.database.clone(), true),
                        (why_not, _) => Pick {
                            connection: on.connection.clone(),
                            database: on.database.clone(),
                            project: on.project.clone(),
                            chosen: false,
                            why_not: why_not.map(unresolved),
                            text: on.database.to_lowercase(),
                        },
                    }
                });
                picks.collect()
            },
        );
        Some(Self {
            query,
            // The targets name their documents themselves.
            answers: Answers {
                wildcards: Default::default(),
                ..answers
            },
            picks,
            paths: vec![Path { way, chosen: true }],
            scoped: scope.is_some(),
            filter: String::new(),
            problem: None,
            group: false,
            pending: false,
            number,
        })
    }

    #[must_use]
    pub const fn query(&self) -> &Query {
        &self.query
    }

    /// The databases that the filter lets through, each with its number, as many as are listed at
    /// once, and how many more there are. What is chosen is always listed.
    #[must_use]
    pub fn listed(&self) -> (Vec<(usize, &Pick)>, usize) {
        let words = self.filter.to_lowercase();
        let lets =
            |pick: &Pick| pick.chosen || words.split_whitespace().all(|it| pick.text.contains(it));
        let mut all = self.picks.iter().enumerate().filter(|(_, pick)| lets(pick));
        let listed: Vec<_> = all.by_ref().take(LISTED_TARGETS).collect();
        (listed, all.count())
    }

    #[must_use]
    pub fn paths(&self) -> &[Path] {
        &self.paths
    }

    /// Whether there are so many databases that they are looked for by name.
    #[must_use]
    pub const fn is_long(&self) -> bool {
        self.picks.len() > MAX_TARGETS
    }

    /// Takes over what the user looks for.
    pub fn look_for(&mut self, text: &str) {
        text.clone_into(&mut self.filter);
    }

    /// Chooses the database with the number `at`, or not.
    pub fn choose(&mut self, at: usize, chosen: bool) {
        if let Some(pick) = self.picks.get_mut(at) {
            pick.chosen = chosen && pick.why_not.is_none();
        }
    }

    /// Reads the collections with the number `at`, or not.
    pub fn choose_path(&mut self, at: usize, chosen: bool) {
        if let Some(path) = self.paths.get_mut(at) {
            path.chosen = chosen;
        }
    }

    /// Takes over what stands in the field of another collection: it is not run without that, nor
    /// is what it reads counted before it is added.
    pub fn type_path(&mut self, typed: &str) {
        self.pending = !self.scoped && !typed.trim().is_empty();
    }

    /// Adds the collection at the path `typed`, or with `group` every collection with that ID.
    /// Whether it can be read.
    pub fn add_path(&mut self, typed: &str, group: bool) -> bool {
        if self.scoped {
            return false;
        }
        let typed = typed.trim().trim_matches('/');
        let way = if group {
            check_id(typed).ok().map(|()| Way::Group {
                id: typed.to_owned(),
                below: None,
            })
        } else {
            CollectionPath::parse(typed)
                .ok()
                .map(|_| Way::Collection(typed.to_owned()))
        };
        self.problem = None;
        let Some(way) = way.filter(|way| way.target().is_some()) else {
            self.problem = Some(if group {
                tr!("Enter the ID of a collection.")
            } else {
                tr!("Enter the path of a collection, such as users/ada/orders.")
            });
            return false;
        };
        if let Some(path) = self.paths.iter_mut().find(|path| path.way == way) {
            path.chosen = true;
        } else if self.paths.len() < MAX_TARGETS {
            self.paths.push(Path { way, chosen: true });
        } else {
            self.problem = Some(too_many());
            return false;
        }
        self.pending = false;
        true
    }

    /// How many targets are chosen.
    #[must_use]
    pub fn count(&self) -> usize {
        let databases = self.picks.iter().filter(|pick| pick.chosen).count();
        let paths = self.paths.iter().filter(|path| path.chosen).count();
        databases.saturating_mul(paths)
    }

    /// Why it cannot run yet.
    #[must_use]
    pub fn refusal(&self) -> Option<String> {
        match self.count() {
            0 => Some(tr!("Choose at least one database and one collection.")),
            count if count > MAX_TARGETS => Some(too_many()),
            _ if self.pending => Some(tr!(
                "Add the collection that you typed, or clear its field."
            )),
            // Its own collection is the first one.
            _ if self.paths.iter().skip(1).any(|path| path.chosen)
                && names_documents(&self.query) =>
            {
                Some(tr!(
                    "The query names a document, in a condition or where it starts or ends. It \
                     runs in several databases, but not on another collection."
                ))
            }
            _ => None,
        }
    }

    /// How many targets there are, and how many documents are read at most when each reads a page
    /// of `page` of them. The offset of the query is read as well.
    #[must_use]
    pub fn cost(&self, page: u32) -> String {
        let limit = self.query.limit.unwrap_or(u32::MAX);
        let each =
            u64::from(page.min(limit)).saturating_add(u64::from(self.query.offset.unwrap_or(0)));
        let count = self.count();
        let all = each.saturating_mul(u64::try_from(count).unwrap_or(u64::MAX));
        tr!(
            one: "{count} target. At most {all} documents are read at first.",
            other: "{count} targets. At most {all} documents are read at first.",
            count = count,
            all = all.to_string()
        )
    }

    /// What was asked, and the targets, once they can be read.
    pub(in super::super) fn settle(self) -> Option<(Query, Answers, Vec<Goal>)> {
        if self.refusal().is_some() {
            return None;
        }
        let mut goals = Vec::new();
        for pick in self.picks.iter().filter(|pick| pick.chosen) {
            goals.extend(
                self.paths
                    .iter()
                    .filter(|path| path.chosen)
                    .map(|path| Goal {
                        connection: pick.connection.clone(),
                        database: pick.database.clone(),
                        way: path.way.clone(),
                    }),
            );
        }
        Some((self.query, self.answers, goals))
    }
}

fn too_many() -> String {
    tr!(
        "A query runs on at most {limit} targets at once.",
        limit = MAX_TARGETS.to_string()
    )
}

/// The path of `way` as it is shown.
#[must_use]
pub fn path_words(way: &Way) -> String {
    let path = inert(way.path()).0;
    match way {
        Way::Collection(_) => path,
        Way::Group { below: None, .. } => tr!("Every collection named {id}", id = path),
        Way::Group {
            below: Some(below), ..
        } => tr!(
            "Every collection named {id} below {path}",
            id = path,
            path = inert(below).0
        ),
    }
}
