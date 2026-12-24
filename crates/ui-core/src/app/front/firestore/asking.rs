//! What a query asks for before it runs (FS-057, FS-208): the values of its parameters, and the
//! IDs of the documents that its path leaves open. The answers live here and in the tab that ran
//! the query, in memory only, and are in no message (SEC-091).

use firecraft_i18n::tr;
use firecraft_model::firestore::query::{
    Answers, ParentSegment, Query, WhenEmpty, query_violations, resolve,
};
use firecraft_model::firestore::{DatabaseName, Edition, Kind, check_id};

use super::collection::Answered;
use super::query::check::{is_unfilled, rule_words};
use super::spot::Spot;
use crate::app::workspace::model::TabId;
use crate::data_views::editors::{Draft, blank};
use crate::data_views::value::inert;
use crate::wire;

/// What an answer is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asks {
    /// The ID of a document in the path of the collection.
    Id,
    Value {
        kind: Kind,
        /// An empty answer leaves its conditions out (FS-208).
        may_be_empty: bool,
    },
}

/// One thing that is asked for.
pub struct Answer {
    /// Its name in the query, which is outside text.
    pub name: String,
    pub asks: Asks,
    draft: Draft,
    /// The user leaves its conditions out.
    pub leave_out: bool,
    /// Why what is typed cannot be the answer.
    pub problem: Option<String>,
}

impl Answer {
    #[must_use]
    pub const fn draft(&self) -> &Draft {
        &self.draft
    }

    /// Whether nothing is answered yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match &self.draft {
            Draft::String(text) => text.is_empty(),
            Draft::Array(items) => items.is_empty(),
            other => is_unfilled(other),
        }
    }

    /// The type of the answer, and what it is for, in words.
    #[must_use]
    pub fn hint(&self) -> String {
        match self.asks {
            Asks::Id => tr!("A document ID in the path"),
            Asks::Value {
                may_be_empty: true, ..
            } => tr!("Left empty, its condition is left out"),
            Asks::Value { .. } => tr!("Needed"),
        }
    }
}

/// What is done once everything is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Then {
    /// Runs the query of the tab.
    Run(TabId),
    /// Calculates the counts, sums and averages of the query of the tab.
    Calculate(TabId),
    /// Opens the query, which names no place yet, and sends nothing.
    Open,
    /// Opens it and runs it there.
    OpenAndRun,
    /// Asks on which targets it runs (FS-211).
    Choose,
}

/// The open question. See the module documentation.
pub struct Asking {
    pub then: Then,
    /// The collection the query reads, as the tab or the query names it.
    pub at: Spot,
    query: Query,
    this: DatabaseName,
    pub edition: Edition,
    answers: Vec<Answer>,
    /// Why the answers together are not a query that can run.
    pub refusal: Option<String>,
    /// Counts the questions, so that a view takes each over anew.
    pub number: u64,
}

/// Counts only (SEC-091).
impl std::fmt::Debug for Asking {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("asking"))
            .field(wire!("then"), &self.then)
            .field(wire!("answers"), &self.answers.len())
            .finish_non_exhaustive()
    }
}

/// The IDs in the path of `spot` for the places that `query` leaves open; none when it is not a
/// collection that the query reads.
#[must_use]
pub fn ids_in(query: &Query, spot: &Spot) -> Option<Answers> {
    let mut path = spot.path()?.split('/');
    let mut answers = Answers::default();
    if query.target.all_descendants {
        return (spot.id() == query.target.collection_id).then_some(answers);
    }
    for segment in &query.target.parent {
        let id = path.next()?;
        match segment {
            ParentSegment::Id(own) if own == id => {}
            ParentSegment::Wildcard(name) => {
                let given = answers.wildcards.insert(name.clone(), id.to_owned());
                // One name is one ID.
                if given.is_some_and(|given| given != id) {
                    return None;
                }
            }
            ParentSegment::Id(_) => return None,
        }
    }
    let ends = path.next() == Some(&*query.target.collection_id) && path.next().is_none();
    ends.then_some(answers)
}

/// The collection that `query` reads with `answers`, in the database that it names or else in
/// that of `base`; none while an ID is missing or cannot be one.
#[must_use]
pub fn place_of(query: &Query, base: &Spot, answers: &Answers) -> Option<Spot> {
    let id = &query.target.collection_id;
    let mut base = base.clone();
    if let Some(named) = &query.database {
        base.database.clone_from(named);
    }
    if query.target.all_descendants {
        return Some(base.at(id.clone()));
    }
    let mut path: Vec<&str> = Vec::new();
    for segment in &query.target.parent {
        path.push(match segment {
            ParentSegment::Id(id) => id,
            ParentSegment::Wildcard(name) => {
                let given = answers.wildcards.get(name)?;
                check_id(given).ok()?;
                given
            }
        });
    }
    path.push(id);
    Some(base.at(path.join("/")))
}

impl Asking {
    /// Asks for what `query` needs, with what was `given` before as a start.
    pub(super) fn new(
        then: Then,
        query: Query,
        at: Spot,
        this: DatabaseName,
        edition: Edition,
        given: &Answered,
        number: u64,
    ) -> Self {
        let Answered { to, answers: given } = given;
        let mut answers: Vec<Answer> = Vec::new();
        for name in query.target.wildcards() {
            if answers.iter().any(|it| it.name == name) {
                continue;
            }
            let known = given.wildcards.get(name).cloned();
            answers.push(Answer {
                name: name.to_owned(),
                asks: Asks::Id,
                draft: Draft::String(known.unwrap_or_default()),
                leave_out: false,
                problem: None,
            });
        }
        if then != Then::Open {
            for parameter in &query.parameters {
                let known = given.values.get(&parameter.name);
                let known = known.filter(|value| value.kind() == parameter.kind);
                let may_be_empty = parameter.when_empty == WhenEmpty::DropCondition;
                let mut answer = Answer {
                    name: parameter.name.clone(),
                    asks: Asks::Value {
                        kind: parameter.kind,
                        may_be_empty,
                    },
                    draft: known
                        .map(|value| Draft::of(value, &this))
                        .or_else(|| blank(parameter.kind, &this))
                        .unwrap_or(Draft::String(String::new())),
                    leave_out: false,
                    problem: None,
                };
                // It was left out the last time, or it is of a type that cannot look empty, such
                // as a boolean, and nobody chose the value that stands there.
                answer.leave_out = may_be_empty
                    && known.is_none()
                    && (to.contains(parameter) || !answer.is_empty());
                answers.push(answer);
            }
        }
        Self {
            then,
            at,
            query,
            this,
            edition,
            answers,
            refusal: None,
            number,
        }
    }

    #[must_use]
    pub fn answers(&self) -> &[Answer] {
        &self.answers
    }

    #[must_use]
    pub const fn this(&self) -> &DatabaseName {
        &self.this
    }

    /// The database that is read: the one the query names, or else that of the tab.
    #[must_use]
    pub fn database(&self) -> &str {
        self.this.database()
    }

    #[must_use]
    pub const fn query(&self) -> &Query {
        &self.query
    }

    /// Takes over what was typed as the answer at `at`. Sends nothing.
    pub fn set(&mut self, at: usize, draft: Draft) {
        if let Some(answer) = self.answers.get_mut(at)
            && answer.draft != draft
        {
            answer.draft = draft;
            answer.problem = None;
            self.refusal = None;
        }
    }

    /// Leaves the conditions of the answer at `at` out, or not.
    pub fn leave_out(&mut self, at: usize, leave_out: bool) {
        if let Some(answer) = self.answers.get_mut(at) {
            answer.leave_out = leave_out;
            answer.problem = None;
            self.refusal = None;
        }
    }

    /// The answers when each can be one and the query can run with them; otherwise each says what
    /// is wrong with it, by its rule and never by what was typed.
    pub(super) fn settle(&mut self) -> Option<Answers> {
        let mut given = Answers::default();
        for answer in &mut self.answers {
            answer.problem = None;
            let empty = answer.is_empty();
            match answer.asks {
                Asks::Id => match &answer.draft {
                    Draft::String(text) if check_id(text).is_ok() => {
                        given.wildcards.insert(answer.name.clone(), text.clone());
                    }
                    _ if empty => answer.problem = Some(tr!("Enter the ID of a document.")),
                    _ => answer.problem = Some(tr!("This cannot be the ID of a document.")),
                },
                Asks::Value { may_be_empty, .. } if empty || answer.leave_out => {
                    if !may_be_empty {
                        answer.problem = Some(tr!("Enter a value."));
                    }
                }
                Asks::Value { .. } => match answer.draft.value(&self.this, self.edition) {
                    Ok(value) => {
                        given.values.insert(answer.name.clone(), value);
                    }
                    Err(error) => {
                        let place = inert(&error.path.text()).0;
                        answer.problem = Some(if place.is_empty() {
                            error.message
                        } else {
                            tr!("{place}: {message}", place = place, message = error.message)
                        });
                    }
                },
            }
        }
        self.refusal = None;
        if self.answers.iter().any(|it| it.problem.is_some()) {
            return None;
        }
        if self.then == Then::Open {
            return Some(given);
        }
        let Ok(whole) = resolve(&self.query, &given) else {
            self.refusal = Some(tr!(
                "The query asks for a value that it does not declare. Mend it in the builder."
            ));
            return None;
        };
        // A long list may pass a limit that the query itself keeps.
        let mut broken = query_violations(&whole).into_iter();
        let broken =
            broken.find(|it| !(self.edition == Edition::Enterprise && it.rule.is_edition_limit()));
        self.refusal = broken.as_ref().map(rule_words);
        self.refusal.is_none().then_some(given)
    }
}
