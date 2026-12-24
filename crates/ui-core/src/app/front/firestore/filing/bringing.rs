//! What the user chooses for the saved queries of a file before they are brought in (FS-058,
//! LOC-045): from a file of saved queries, and from a whole settings file.
//!
//! Each choice is told to the engine at once, whose answer says what the file then does: the
//! names that get a number, and what is left without a connection.

use std::collections::{BTreeMap, BTreeSet};

use firecraft_engine::commands::query_files::{
    Ambiguous, CHOICE_MISSING, CHOICE_REFUSED, CONNECTION_REFUSED, ConnectionChoice, Existing,
    ImportedQuery, QueriesImport, QueryChoice, QueryChoices,
};
use firecraft_engine::commands::saved_queries::{
    DATABASE_DIFFERS, KeepDatabase, MAX_QUERIES, TOO_MANY,
};
use firecraft_engine::settings;
use firecraft_i18n::tr;
use firecraft_model::Error;

use crate::tokens::data::LISTED_IMPORTS;
use crate::wire;

/// What the engine says of the saved queries of a file, and what the user chose.
#[derive(Clone, Default)]
pub struct QueryPicks {
    pub review: QueriesImport,
    /// The queries in the order they are listed: those that wait for a choice come first.
    order: Vec<usize>,
    /// What becomes of each that is saved here already, by its ID: nothing is chosen at first.
    existing: BTreeMap<String, Existing>,
    /// The connections that were chosen, by the ID in the file.
    connections: BTreeMap<String, String>,
    /// Which database is kept where the scope and the query name two.
    pub keep: Option<KeepDatabase>,
    page: usize,
}

/// The file is the user's (SEC-091).
impl std::fmt::Debug for QueryPicks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("query_picks"))
            .field(wire!("review"), &self.review)
            .finish_non_exhaustive()
    }
}

impl QueryPicks {
    #[must_use]
    pub fn new(review: QueriesImport) -> Self {
        let (mut order, others): (Vec<usize>, Vec<usize>) =
            (0..review.queries.len()).partition(|at| review.queries.get(*at).is_some_and(is_saved));
        order.extend(others);
        Self {
            review,
            order,
            ..Self::default()
        }
    }

    /// Takes in what the engine says of the same file with what was chosen.
    pub(in crate::app::front) fn renew(&mut self, review: QueriesImport) {
        let asked = &review.ambiguous;
        self.connections
            .retain(|from, _| asked.iter().any(|of| of.from == *from));
        let saved = review.queries.iter().filter(|query| is_saved(query));
        let saved: BTreeSet<&str> = saved.map(|query| query.id.as_str()).collect();
        self.existing.retain(|id, _| saved.contains(id.as_str()));
        self.review = review;
    }

    /// What to send of it.
    #[must_use]
    pub fn choices(&self) -> QueryChoices {
        let existing = self.existing.iter();
        let connections = self.connections.iter();
        QueryChoices {
            existing: None,
            choices: existing
                .map(|(id, choice)| QueryChoice {
                    id: id.clone(),
                    choice: *choice,
                })
                .collect(),
            connections: connections
                .map(|(from, to)| ConnectionChoice {
                    from: from.clone(),
                    to: to.clone(),
                })
                .collect(),
            keep_database: self.keep.filter(|_| self.review.differing > 0),
        }
    }

    // ----- what is listed -----------------------------------------------------------------------

    /// The queries of the page that is shown.
    pub fn listed(&self) -> impl Iterator<Item = &ImportedQuery> {
        let first = self.page.saturating_mul(LISTED_IMPORTS);
        let page = self.order.iter().skip(first).take(LISTED_IMPORTS);
        page.filter_map(|at| self.review.queries.get(*at))
    }

    /// The numbers of the first and the last that is shown, from one.
    #[must_use]
    pub fn shown(&self) -> (usize, usize) {
        let first = self.page.saturating_mul(LISTED_IMPORTS);
        let last = first.saturating_add(LISTED_IMPORTS).min(self.order.len());
        (first.saturating_add(1).min(last), last)
    }

    /// Whether there is a page before the one that is shown, and one after it.
    #[must_use]
    pub fn more(&self) -> (bool, bool) {
        (self.page > 0, self.shown().1 < self.order.len())
    }

    /// Shows the next page, or the one before.
    pub fn turn(&mut self, on: bool) {
        match (on, self.more()) {
            (true, (_, true)) => self.page = self.page.saturating_add(1),
            (false, (true, _)) => self.page = self.page.saturating_sub(1),
            _ => {}
        }
    }

    // ----- what is chosen -----------------------------------------------------------------------

    /// What becomes of the query `id`.
    #[must_use]
    pub fn chosen(&self, id: &str) -> Option<Existing> {
        self.existing.get(id).copied()
    }

    pub fn choose(&mut self, id: &str, choice: Existing) {
        self.existing.insert(id.to_owned(), choice);
    }

    /// What becomes of every one that is saved here already, when it is the same for all.
    #[must_use]
    pub fn chosen_for_all(&self) -> Option<Existing> {
        let first = self.existing.values().next().copied()?;
        let same = self.existing.values().all(|choice| *choice == first);
        (same && self.unchosen() == 0).then_some(first)
    }

    /// Chooses the same for every one of them; each can then be chosen anew.
    pub fn choose_for_all(&mut self, choice: Existing) {
        let saved = self.review.queries.iter().filter(|query| is_saved(query));
        self.existing = saved.map(|query| (query.id.clone(), choice)).collect();
    }

    /// Which of the candidates of `of` was chosen.
    #[must_use]
    pub fn connection(&self, of: &Ambiguous) -> Option<usize> {
        let id = self.connections.get(&of.from)?;
        of.candidates.iter().position(|it| it.id == *id)
    }

    /// Chooses the candidate `at` for the connection `of` of the file; none leaves it open.
    pub fn choose_connection(&mut self, of: usize, at: Option<usize>) {
        let Some(of) = self.review.ambiguous.get(of) else {
            return;
        };
        match at.and_then(|at| of.candidates.get(at)) {
            Some(candidate) => {
                self.connections
                    .insert(of.from.clone(), candidate.id.clone());
            }
            None => {
                self.connections.remove(&of.from);
            }
        }
    }

    // ----- whether it can be brought in ---------------------------------------------------------

    /// How many are saved here already and have no choice yet.
    #[must_use]
    pub fn unchosen(&self) -> usize {
        self.review.existing.saturating_sub(self.existing.len())
    }

    /// How many would be brought in.
    #[must_use]
    pub fn changes(&self) -> usize {
        let taken = self.existing.values();
        let taken = taken.filter(|choice| **choice != Existing::Skip).count();
        let new = self.review.total.saturating_sub(self.review.existing);
        new.saturating_add(taken)
    }

    /// What is still to be chosen.
    #[must_use]
    pub fn waits(&self) -> Option<String> {
        if self.unchosen() > 0 {
            return Some(tr!(
                one: "Choose what becomes of the query that is saved here already.",
                other: "Choose what becomes of the {count} queries that are saved here already.",
                count = self.unchosen()
            ));
        }
        (self.review.differing > 0 && self.keep.is_none())
            .then(|| tr!("Choose the database of the queries that name two."))
    }

    /// Why they cannot be brought in as it is chosen now.
    #[must_use]
    pub fn refusal(&self) -> Option<String> {
        if self.review.total == 0 {
            return Some(tr!("The file holds no saved query."));
        }
        self.waits()
            .or_else(|| (self.changes() == 0).then(|| tr!("Nothing would be brought in.")))
    }

    /// Whether a saved query is replaced, which cannot be undone.
    #[must_use]
    pub fn replaces(&self) -> usize {
        let choices = self.existing.values();
        choices
            .filter(|choice| **choice == Existing::Replace)
            .count()
    }
}

const fn is_saved(query: &ImportedQuery) -> bool {
    query.saved_as.is_some()
}

/// What was brought in.
#[must_use]
pub fn brought(output: &QueriesImport) -> String {
    let mut parts = Vec::new();
    let mut part = |count: usize, words: fn(usize) -> String| {
        if count > 0 {
            parts.push(words(count));
        }
    };
    part(
        output.added,
        |count| tr!(one: "{count} added", other: "{count} added", count = count),
    );
    part(
        output.copied,
        |count| tr!(one: "{count} added as a copy", other: "{count} added as copies", count = count),
    );
    part(
        output.replaced,
        |count| tr!(one: "{count} replaced", other: "{count} replaced", count = count),
    );
    part(
        output.skipped,
        |count| tr!(one: "{count} left out", other: "{count} left out", count = count),
    );
    part(output.renamed, |count| {
        tr!(
            one: "{count} got a number, as its name was taken",
            other: "{count} got a number, as their names were taken",
            count = count
        )
    });
    if parts.is_empty() {
        parts.push(tr!("none in the file"));
    }
    let mut said = vec![tr!("Saved queries: {list}.", list = parts.join(", "))];
    said.extend(unresolved_words(output.unresolved));
    said.join(" ")
}

/// How many entries have no connection here; nothing when each has one.
#[must_use]
pub fn unresolved_words(count: usize) -> Option<String> {
    (count > 0).then(|| {
        tr!(
            one: "{count} database or connection that they are saved for has no match here: it \
                  stays named, and no query runs on it.",
            other: "{count} databases or connections that they are saved for have no match here: \
                    they stay named, and no query runs on them.",
            count = count
        )
    })
}

/// Why the saved queries of the file `name` were not brought in; nothing for a refusal that is
/// not about them. The file is never quoted (SEC-128).
pub(crate) fn queries_refusal(error: &Error, name: &str) -> Option<String> {
    let code = error.code();
    let text = |fact: &str| {
        let fact = error.fact(fact)?;
        fact.as_text().map(str::to_owned)
    };
    let number = |fact: &str| {
        error
            .fact(fact)
            .map_or_else(String::new, |it| it.to_string())
    };
    let changed = [
        CHOICE_MISSING,
        CHOICE_REFUSED,
        CONNECTION_REFUSED,
        DATABASE_DIFFERS,
    ];
    if changed.contains(&code) {
        return Some(tr!(
            "{name} was not imported: what is saved here changed after it was read. Nothing was \
             changed; import it again.",
            name = name
        ));
    }
    if code == TOO_MANY {
        return Some(tr!(
            "{name} was not imported: there would be more than {limit} saved queries. Nothing \
             was changed.",
            name = name,
            limit = MAX_QUERIES.to_string()
        ));
    }
    let of_queries = text(wire!("section")).as_deref() == Some(settings::saved_queries::SECTION);
    if code != settings::FILE_INVALID_SECTION || !of_queries {
        return None;
    }
    let problem = text(wire!("problem"));
    let member = text(wire!("member"));
    Some(match (problem.as_deref(), member) {
        (Some(it), _) if it == wire!("too_many") => tr!(
            "{name} was not imported: it holds more than {limit} saved queries.",
            name = name,
            limit = number(wire!("limit"))
        ),
        (Some(it), _) if it == wire!("not_a_list") => tr!(
            "{name} was not imported: its savedQueries section is not a list.",
            name = name
        ),
        (Some(it), _) if it == wire!("duplicate") => tr!(
            "{name} was not imported: saved query {item} has the same ID as one before it.",
            name = name,
            item = number(wire!("item"))
        ),
        (_, Some(member)) => tr!(
            "{name} was not imported: saved query {item} has a value it cannot have, in \
             {member}. Nothing was changed.",
            name = name,
            item = number(wire!("item")),
            member = member
        ),
        _ => tr!(
            "{name} was not imported: saved query {item} is not one that this version reads.",
            name = name,
            item = number(wire!("item"))
        ),
    })
}
