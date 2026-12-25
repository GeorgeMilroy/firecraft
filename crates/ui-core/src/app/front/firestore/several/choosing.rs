//! Which targets a query runs on (FS-211, FS-212): the databases that are known on every saved
//! connection, and the collections in them. Nothing is read to offer them, and what a run reads is
//! said before it is sent.

use firecraft_engine::commands::saved_queries::DatabaseView;
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::firestore::queries::MAX_TARGETS;
use firecraft_i18n::tr;
use firecraft_model::firestore::query::{Answers, ParentSegment, Query, names_documents};
use firecraft_model::firestore::{CollectionPath, check_id};

use super::super::spot::Spot;
use super::goal::{Goal, Way};
use super::picks::Picks;
use crate::app::connections::Connections;
use crate::data_views::value::inert;
use crate::wire;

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
    pub databases: Picks,
    paths: Vec<Path>,
    /// The databases are those of a saved query's scope, and there are no others (FS-212).
    pub scoped: bool,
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
            .field(wire!("databases"), &self.databases)
            .field(wire!("paths"), &self.paths.len())
            .finish_non_exhaustive()
    }
}

impl Choosing {
    /// Whether a database of the connection `id` is offered or chosen.
    pub(in super::super) fn names(&self, id: &str) -> bool {
        self.databases.names(id)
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
        let databases = match scope {
            Some(scope) => Picks::scoped(scope, connections),
            None => Picks::known((&at.connection, &at.database), connections, known),
        };
        Some(Self {
            query,
            // The targets name their documents themselves.
            answers: Answers {
                wildcards: Default::default(),
                ..answers
            },
            databases,
            paths: vec![Path { way, chosen: true }],
            scoped: scope.is_some(),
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

    #[must_use]
    pub fn paths(&self) -> &[Path] {
        &self.paths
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
        let databases = self.databases.chosen().count();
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
        for pick in self.databases.chosen() {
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
