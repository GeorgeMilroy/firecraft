//! What the user chooses for the saved queries of a file before they are brought in (FS-058,
//! LOC-045): from a file of saved queries, and from a whole settings file.
//!
//! Each choice is told to the engine at once, whose answer says what the file then does: the
//! names that get a number, and what is left without a connection.

use std::collections::{BTreeMap, BTreeSet};

use firecraft_engine::commands::query_files::{
    Ambiguous, CHOICE_MISSING, CHOICE_REFUSED, CONNECTION_REFUSED, Candidate, ConnectionChoice,
    Existing, ImportedQuery, QueriesImport, QueryChoice, QueryChoices,
};
use firecraft_engine::commands::saved_queries::{
    DATABASE_DIFFERS, KeepDatabase, MAX_QUERIES, TOO_MANY,
};
use firecraft_engine::settings;
use firecraft_i18n::tr;
use firecraft_model::Error;

use crate::tokens::data::{LISTED_CANDIDATES, LISTED_IMPORTS, LISTED_UNSURE};
use crate::wire;

/// One page of a list, of which so many `each` time are shown.
#[derive(Clone, Copy, Default)]
struct Page(usize);

impl Page {
    const fn first(self, each: usize) -> usize {
        self.0.saturating_mul(each)
    }

    /// The numbers of the first and the last that is shown, from one.
    fn shown(self, each: usize, all: usize) -> (usize, usize) {
        let last = self.first(each).saturating_add(each).min(all);
        (self.first(each).saturating_add(1).min(last), last)
    }

    /// Whether there is a page before the one that is shown, and one after it.
    fn more(self, each: usize, all: usize) -> (bool, bool) {
        (self.0 > 0, self.shown(each, all).1 < all)
    }

    /// The next page, or the one before.
    fn turn(&mut self, on: bool, each: usize, all: usize) {
        match (on, self.more(each, all)) {
            (true, (_, true)) => self.0 = self.0.saturating_add(1),
            (false, (true, _)) => self.0 = self.0.saturating_sub(1),
            _ => {}
        }
    }
}

/// Which connection of the file is meant: a file can name one ID with several projects and
/// destinations, and each is asked about on its own.
type Asked = (String, String, bool);

fn asked_as(of: &Ambiguous) -> Asked {
    (of.from.clone(), of.project.clone(), of.emulator)
}

/// What the engine says of the saved queries of a file, and what the user chose.
#[derive(Clone, Default)]
pub struct QueryPicks {
    pub review: QueriesImport,
    /// The queries in the order they are listed: those that wait for a choice come first.
    order: Vec<usize>,
    /// What becomes of each that is saved here already, by its ID: nothing is chosen at first.
    existing: BTreeMap<String, Existing>,
    /// The connections that were chosen.
    connections: BTreeMap<Asked, String>,
    /// Which database is kept where the scope and the query name two.
    pub keep: Option<KeepDatabase>,
    page: Page,
    /// Which of the connections that could be several are listed, and which candidates of each.
    asked_page: Page,
    candidate_pages: BTreeMap<Asked, Page>,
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
            .retain(|key, _| asked.iter().any(|of| asked_as(of) == *key));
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
                .map(|((from, project, emulator), to)| ConnectionChoice {
                    from: from.clone(),
                    project: Some(project.clone()),
                    emulator: Some(*emulator),
                    to: to.clone(),
                })
                .collect(),
            keep_database: self.keep.filter(|_| self.review.differing > 0),
        }
    }

    // ----- what is listed -----------------------------------------------------------------------

    /// The queries of the page that is shown.
    pub fn listed(&self) -> impl Iterator<Item = &ImportedQuery> {
        let first = self.page.first(LISTED_IMPORTS);
        let page = self.order.iter().skip(first).take(LISTED_IMPORTS);
        page.filter_map(|at| self.review.queries.get(*at))
    }

    /// The numbers of the first and the last that is shown, from one.
    #[must_use]
    pub fn shown(&self) -> (usize, usize) {
        self.page.shown(LISTED_IMPORTS, self.order.len())
    }

    /// Whether there is a page before the one that is shown, and one after it.
    #[must_use]
    pub fn more(&self) -> (bool, bool) {
        self.page.more(LISTED_IMPORTS, self.order.len())
    }

    /// Shows the next page, or the one before.
    pub fn turn(&mut self, on: bool) {
        self.page.turn(on, LISTED_IMPORTS, self.order.len());
    }

    /// The connections of the page that is shown which could be several of those saved here, each
    /// with its number.
    pub fn asked(&self) -> impl Iterator<Item = (usize, &Ambiguous)> {
        let first = self.asked_page.first(LISTED_UNSURE);
        let all = self.review.ambiguous.iter().enumerate();
        all.skip(first).take(LISTED_UNSURE)
    }

    /// As [`Self::shown`] and [`Self::more`], of [`Self::asked`].
    #[must_use]
    pub fn asked_shown(&self) -> ((usize, usize), (bool, bool)) {
        let all = self.review.ambiguous.len();
        let page = self.asked_page;
        (
            page.shown(LISTED_UNSURE, all),
            page.more(LISTED_UNSURE, all),
        )
    }

    pub fn turn_asked(&mut self, on: bool) {
        let all = self.review.ambiguous.len();
        self.asked_page.turn(on, LISTED_UNSURE, all);
    }

    fn candidates_page(&self, of: &Ambiguous) -> Page {
        let page = self.candidate_pages.get(&asked_as(of));
        page.copied().unwrap_or_default()
    }

    /// The candidates of `of` on the page that is shown, each with its number.
    pub fn candidates<'a>(
        &self,
        of: &'a Ambiguous,
    ) -> impl Iterator<Item = (usize, &'a Candidate)> + use<'a> {
        let first = self.candidates_page(of).first(LISTED_CANDIDATES);
        let all = of.candidates.iter().enumerate();
        all.skip(first).take(LISTED_CANDIDATES)
    }

    /// As [`Self::shown`] and [`Self::more`], of [`Self::candidates`].
    #[must_use]
    pub fn candidates_shown(&self, of: &Ambiguous) -> ((usize, usize), (bool, bool)) {
        let (page, all) = (self.candidates_page(of), of.candidates.len());
        (
            page.shown(LISTED_CANDIDATES, all),
            page.more(LISTED_CANDIDATES, all),
        )
    }

    /// Shows other candidates of the connection with the number `of`.
    pub fn turn_candidates(&mut self, of: usize, on: bool) {
        if let Some(of) = self.review.ambiguous.get(of) {
            let mut page = self.candidates_page(of);
            page.turn(on, LISTED_CANDIDATES, of.candidates.len());
            self.candidate_pages.insert(asked_as(of), page);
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
        let id = self.connections.get(&asked_as(of))?;
        of.candidates.iter().position(|it| it.id == *id)
    }

    /// Chooses the candidate `at` for the connection `of` of the file; none leaves it open.
    pub fn choose_connection(&mut self, of: usize, at: Option<usize>) {
        let Some(of) = self.review.ambiguous.get(of) else {
            return;
        };
        match at.and_then(|at| of.candidates.get(at)) {
            Some(candidate) => {
                self.connections.insert(asked_as(of), candidate.id.clone());
            }
            None => {
                self.connections.remove(&asked_as(of));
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
    said.extend(unresolved_words(output));
    said.join(" ")
}

/// How many of what the queries are saved for no query runs on here, and why: nothing when each has
/// its connection.
#[must_use]
pub fn unresolved_words(review: &QueriesImport) -> Vec<String> {
    let open = review.ambiguous.iter().filter(|of| of.chosen.is_none());
    let open = open.fold(0_usize, |sum, of| sum.saturating_add(of.entries));
    let unmatched = review.unresolved.saturating_sub(open);
    let open = (open > 0).then(|| {
        tr!(
            one: "{count} database or connection that they are saved for could be several of yours, \
                  and none of them is chosen: it stays named, and no query runs on it.",
            other: "{count} databases or connections that they are saved for could each be several \
                    of yours, and none of them is chosen: they stay named, and no query runs on \
                    them.",
            count = open
        )
    });
    let changed = (review.project_changed > 0).then(|| {
        tr!(
            one: "{count} database that they are saved for is of a connection that is another \
                  project's here: it stays named, and no query runs on it.",
            other: "{count} databases that they are saved for are of connections that are another \
                    project's here: they stay named, and no query runs on them.",
            count = review.project_changed
        )
    });
    let unmatched = (unmatched > 0).then(|| {
        tr!(
            one: "{count} database or connection that they are saved for has no match here: it \
                  stays named, and no query runs on it.",
            other: "{count} databases or connections that they are saved for have no match here: \
                    they stay named, and no query runs on them.",
            count = unmatched
        )
    });
    [open, unmatched, changed].into_iter().flatten().collect()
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
