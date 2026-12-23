//! Find (UX-108): searching what a view shows of all that is loaded, a slice at a time, so that
//! no frame waits for it. The matches are counted as they are found. The current one is known by
//! what it is in, so that it stays there when rows come or change places.

use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use firecraft_i18n::tr;

use super::find::matches;
use super::json_state::find_in;
use crate::tokens::data::{FIND_MATCHES, FIND_PART_BYTES, FIND_SLICE_BYTES, FIND_TEXT};
use crate::wire;

/// What is searched: units, such as rows or lines, of which each has parts, such as cells. Both
/// are in the order in which the view shows them.
pub trait Ground {
    /// How many units there are.
    fn count(&self) -> usize;
    /// What tells a unit from the others wherever it is, such as the path of its document.
    fn identity(&self, unit: usize) -> u64;
    /// Gives each part of a unit to `visit`: what tells it from the unit's others, and its text.
    fn visit(&self, unit: usize, visit: &mut dyn FnMut(u64, &str));
    /// Whether each occurrence is a match of its own, as in a text, or each part with one.
    fn counts_occurrences(&self) -> bool {
        false
    }
}

/// What tells `thing` from others, as a number.
#[must_use]
pub fn mark_of(thing: &(impl Hash + ?Sized)) -> u64 {
    let mut hasher = DefaultHasher::new();
    thing.hash(&mut hasher);
    hasher.finish()
}

/// A match: the unit and the part it is in, and where in the text of the part it is when each
/// occurrence counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub unit: usize,
    pub part: u64,
    pub range: Range<usize>,
}

/// Whether something that is drawn holds a match.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Found {
    #[default]
    No,
    Match,
    /// It is the current one.
    Current,
}

/// The current match of before, sought in what is shown now.
#[derive(Clone)]
struct Sought {
    unit: usize,
    identity: u64,
    part: u64,
    from: usize,
    /// The first match after its part, once its unit was seen; none in the unit while the part
    /// was not passed.
    after_part: Option<usize>,
    /// Its unit is there.
    met: bool,
    /// The first match from where its unit was.
    after_unit: Option<usize>,
}

/// See the module documentation.
#[derive(Default)]
pub struct Search {
    query: String,
    match_case: bool,
    hits: Vec<Hit>,
    /// The unit that is searched next.
    next: usize,
    ended: bool,
    /// There are more matches than are kept.
    cut: bool,
    current: Option<usize>,
    sought: Option<Sought>,
    /// The current match is to be brought into view.
    reveal: bool,
}

/// What is searched for and where it is are the project's data (SEC-091): counts only.
impl fmt::Debug for Search {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct(wire!("search"))
            .field(wire!("query"), &self.query.len())
            .field(wire!("matches"), &self.hits.len())
            .field(wire!("ended"), &self.ended)
            .finish_non_exhaustive()
    }
}

impl Search {
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    #[must_use]
    pub const fn matches_case(&self) -> bool {
        self.match_case
    }

    /// Searches for another text, from the start. Whether it is another one.
    pub fn seek(&mut self, query: &str, match_case: bool) -> bool {
        let long = query.chars().nth(FIND_TEXT).is_some();
        let query = if long { "" } else { query };
        if self.query == query && self.match_case == match_case {
            return false;
        }
        query.clone_into(&mut self.query);
        self.match_case = match_case;
        self.elsewhere();
        self.reveal = true;
        true
    }

    /// Searches something else for the same text. What is in view stays.
    pub fn elsewhere(&mut self) {
        self.clear();
        self.sought = None;
        self.reveal = false;
    }

    /// What is searched changed, `before` it or its order: the current match is looked for again.
    pub fn again(&mut self, identity: Option<u64>) {
        if let (Some(hit), Some(identity)) = (self.current(), identity) {
            self.sought = Some(Sought {
                unit: hit.unit,
                identity,
                part: hit.part,
                from: hit.range.start,
                after_part: None,
                met: false,
                after_unit: None,
            });
        } else if let Some(sought) = &mut self.sought {
            // It changed once more before the match was found.
            sought.after_part = None;
            sought.after_unit = None;
            sought.met = false;
        }
        self.clear();
    }

    fn clear(&mut self) {
        self.hits = Vec::new();
        self.next = 0;
        self.ended = self.query.is_empty();
        self.cut = false;
        self.current = None;
    }

    /// Whether there is more to search.
    #[must_use]
    pub const fn is_running(&self) -> bool {
        !self.ended
    }

    /// Searches the next slice of `ground`.
    pub fn step(&mut self, ground: &dyn Ground) {
        let mut spent = 0_usize;
        while !self.ended && spent < FIND_SLICE_BYTES {
            if self.next >= ground.count() || self.cut {
                self.end();
                return;
            }
            spent = spent.saturating_add(self.search(self.next, ground));
            self.next = self.next.saturating_add(1);
        }
    }

    /// Searches one unit, and says what that cost.
    fn search(&mut self, unit: usize, ground: &dyn Ground) -> usize {
        let first = self.hits.len();
        let of_sought = self
            .sought
            .as_ref()
            .is_some_and(|sought| ground.identity(unit) == sought.identity);
        let each = ground.counts_occurrences();
        let mut cost = FIND_PART_BYTES;
        // The place among the matches after which the part of the match of before comes.
        let mut passed = None;
        let sought_part = self.sought.as_ref().map(|sought| sought.part);
        ground.visit(unit, &mut |part, text| {
            cost = cost
                .saturating_add(text.len())
                .saturating_add(FIND_PART_BYTES);
            if of_sought && sought_part == Some(part) {
                passed = Some(self.hits.len());
            }
            if each {
                let found = find_in(text, &self.query, self.match_case);
                let hit = |range| Hit { unit, part, range };
                self.hits.extend(found.into_iter().map(hit));
            } else if matches(text, &self.query, self.match_case) {
                self.hits.push(Hit {
                    unit,
                    part,
                    range: Range::default(),
                });
            }
        });
        if self.hits.len() > FIND_MATCHES {
            self.hits.truncate(FIND_MATCHES);
            self.cut = true;
        }
        self.follow(unit, first, of_sought, passed);
        cost
    }

    /// Makes the match of before current when it is among those from `first` on, which `unit` has.
    fn follow(&mut self, unit: usize, first: usize, is_its: bool, passed: Option<usize>) {
        let count = self.hits.len();
        let Some(sought) = &mut self.sought else {
            if self.current.is_none() && count > 0 {
                self.current = Some(0);
            }
            return;
        };
        if is_its {
            sought.met = true;
            let from = passed.unwrap_or(first);
            let there = self.hits.iter().enumerate().skip(from).find(|(_, hit)| {
                hit.unit == unit && (hit.part != sought.part || hit.range.start >= sought.from)
            });
            if let Some((at, hit)) = there {
                if hit.part == sought.part && hit.range.start == sought.from {
                    self.current = Some(at);
                    self.sought = None;
                    return;
                }
                sought.after_part = Some(at);
            }
        } else if sought.met && sought.after_part.is_none() && count > first {
            sought.after_part = Some(first);
        }
        if unit >= sought.unit && sought.after_unit.is_none() && count > first {
            sought.after_unit = Some(first);
        }
        // Whatever comes later is farther away.
        if sought.met
            && let Some(at) = sought.after_part
        {
            self.current = Some(at);
            self.sought = None;
        }
    }

    fn end(&mut self) {
        self.ended = true;
        if let Some(sought) = self.sought.take() {
            // Without one after it, the last one is the nearest.
            let last = self.hits.len().checked_sub(1);
            let after = if sought.met { None } else { sought.after_unit };
            self.current = after.or(last);
        }
    }

    /// Goes to the next match, after the last back to the first, or to the one before.
    pub fn go(&mut self, forward: bool) {
        let Some(last) = self.hits.len().checked_sub(1) else {
            return;
        };
        self.sought = None;
        self.current = Some(match (self.current, forward) {
            (None, true) => 0,
            (None, false) => last,
            (Some(at), true) if at >= last => 0,
            (Some(at), true) => at.saturating_add(1),
            (Some(0), false) => last,
            (Some(at), false) => at.saturating_sub(1),
        });
        self.reveal = true;
    }

    #[must_use]
    pub fn current(&self) -> Option<&Hit> {
        self.hits.get(self.current?)
    }

    /// The current match, when it is to be brought into view: once.
    pub fn to_reveal(&mut self) -> Option<Hit> {
        if !self.reveal {
            return None;
        }
        let hit = self.current()?.clone();
        self.reveal = false;
        Some(hit)
    }

    /// The matches in `unit`, each with whether it is the current one.
    pub fn of_unit(&self, unit: usize) -> impl Iterator<Item = (&Hit, bool)> {
        let from = self.hits.partition_point(|hit| hit.unit < unit);
        let hits = self.hits.iter().enumerate().skip(from);
        hits.take_while(move |(_, hit)| hit.unit == unit)
            .map(|(at, hit)| (hit, self.current == Some(at)))
    }

    /// Whether `part` of `unit` holds a match.
    #[must_use]
    pub fn found(&self, unit: usize, part: u64) -> Found {
        match self.of_unit(unit).find(|(hit, _)| hit.part == part) {
            None => Found::No,
            Some((_, false)) => Found::Match,
            Some((_, true)) => Found::Current,
        }
    }

    #[must_use]
    pub fn count(&self) -> usize {
        self.hits.len()
    }

    /// "N of M", or what else is to be said of the matches; nothing before a text is typed.
    #[must_use]
    pub fn position(&self) -> String {
        let total = self.hits.len();
        let running = !self.ended;
        if self.query.is_empty() {
            return String::new();
        }
        if total == 0 {
            return if running {
                tr!("Searching…")
            } else {
                tr!("No matches")
            };
        }
        let Some(at) = self.current else {
            return tr!("Searching…");
        };
        let at = at.saturating_add(1).to_string();
        let total = total.to_string();
        if self.cut {
            tr!(
                "{current} of more than {total}",
                current = at,
                total = total
            )
        } else if running {
            tr!("{current} of {total} so far", current = at, total = total)
        } else {
            tr!("{current} of {total}", current = at, total = total)
        }
    }
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::{Found, Ground, Search, mark_of};
    use crate::tokens::data::{FIND_MATCHES, FIND_SLICE_BYTES, FIND_TEXT};

    /// Rows of cells, each row with a name.
    #[derive(Clone)]
    struct Rows(Vec<(&'static str, Vec<String>)>, bool);

    impl Ground for Rows {
        fn count(&self) -> usize {
            self.0.len()
        }

        fn identity(&self, unit: usize) -> u64 {
            mark_of(self.0[unit].0)
        }

        fn visit(&self, unit: usize, visit: &mut dyn FnMut(u64, &str)) {
            for (at, text) in self.0[unit].1.iter().enumerate() {
                visit(mark_of(&at), text);
            }
        }

        fn counts_occurrences(&self) -> bool {
            self.1
        }
    }

    fn rows(all: &[(&'static str, &[&str])]) -> Rows {
        let row = |(name, cells): &(&'static str, &[&str])| {
            (*name, cells.iter().map(|text| (*text).to_owned()).collect())
        };
        Rows(all.iter().map(row).collect(), false)
    }

    fn run(search: &mut Search, ground: &Rows) {
        while search.is_running() {
            search.step(ground);
        }
    }

    fn places(search: &Search, ground: &Rows) -> Vec<(&'static str, usize)> {
        let cell = |hit: &super::Hit| {
            let cells = 0..ground.0[hit.unit].1.len();
            let at = cells.into_iter().find(|at| mark_of(at) == hit.part);
            (ground.0[hit.unit].0, at.unwrap())
        };
        search.hits.iter().map(cell).collect()
    }

    fn current(search: &Search, ground: &Rows) -> (&'static str, usize) {
        places(search, ground)[search.current.unwrap()]
    }

    /// As the view does it: the identity is that of what was searched before.
    fn change(search: &mut Search, before: &Rows, after: &Rows) {
        let identity = search.current().map(|hit| before.identity(hit.unit));
        search.again(identity);
        run(search, after);
    }

    #[test]
    fn the_matches_are_counted_and_stepped_through_round_and_round() {
        covers!(UI: "UX-108");
        let ground = rows(&[
            ("a", &["Lisbon", "x"]),
            ("b", &["x", "porto"]),
            ("c", &["LISBON", "lisbon"]),
        ]);
        let mut search = Search::default();
        assert_eq!(search.position(), "");
        assert!(search.seek("lisbon", false));
        assert!(!search.seek("lisbon", false), "the same text");
        assert_eq!(search.position(), "Searching…");
        run(&mut search, &ground);
        assert_eq!(places(&search, &ground), [("a", 0), ("c", 0), ("c", 1)]);
        assert_eq!(search.position(), "1 of 3");
        assert!(search.to_reveal().is_some());
        assert!(search.to_reveal().is_none(), "it is brought into view once");
        search.go(false);
        assert_eq!(search.position(), "3 of 3");
        search.go(true);
        assert_eq!(search.position(), "1 of 3");
        assert_eq!(search.found(0, mark_of(&0_usize)), Found::Current);
        assert_eq!(search.found(2, mark_of(&1_usize)), Found::Match);
        assert_eq!(search.found(1, mark_of(&1_usize)), Found::No);
        search.seek("lisbon", true);
        run(&mut search, &ground);
        assert_eq!(places(&search, &ground), [("c", 1)]);
        search.seek("nowhere", true);
        run(&mut search, &ground);
        assert_eq!(search.position(), "No matches");
        search.go(true);
        assert!(search.current().is_none());
        search.seek("", true);
        assert_eq!(search.position(), "");
    }

    #[test]
    fn the_current_match_stays_on_its_cell_when_rows_come_or_change_places() {
        covers!(UI: "UX-108");
        let ground = rows(&[("a", &["x"]), ("b", &["x", "x"]), ("c", &["x"])]);
        let mut search = Search::default();
        search.seek("x", false);
        run(&mut search, &ground);
        search.go(true);
        search.go(true);
        let _ = search.to_reveal();
        assert_eq!(current(&search, &ground), ("b", 1));
        let more = rows(&[
            ("a", &["x"]),
            ("new", &["x"]),
            ("b", &["x", "x"]),
            ("c", &["x"]),
        ]);
        change(&mut search, &ground, &more);
        assert_eq!(current(&search, &more), ("b", 1));
        assert_eq!(search.position(), "4 of 5");
        assert!(search.to_reveal().is_none(), "the view does not move");
        let turned = rows(&[("c", &["x"]), ("b", &["x", "x"]), ("a", &["x"])]);
        change(&mut search, &more, &turned);
        assert_eq!(current(&search, &turned), ("b", 1));
        // It changes again before anything was searched.
        search.again(search.current().map(|hit| turned.identity(hit.unit)));
        search.again(None);
        run(&mut search, &more);
        assert_eq!(current(&search, &more), ("b", 1));
    }

    #[test]
    fn the_nearest_match_after_a_cell_that_is_gone_becomes_current() {
        covers!(UI: "UX-108");
        let ground = rows(&[
            ("a", &["x", ""]),
            ("b", &["x", "x"]),
            ("c", &["", "x"]),
            ("d", &["x"]),
        ]);
        let begin = |steps: usize| {
            let mut search = Search::default();
            search.seek("x", false);
            run(&mut search, &ground);
            (0..steps).for_each(|_| search.go(true));
            search
        };
        // The cell holds something else now: the next one of its row.
        let mut search = begin(1);
        let other = rows(&[
            ("a", &["x", ""]),
            ("b", &["", "x"]),
            ("c", &["", "x"]),
            ("d", &["x"]),
        ]);
        change(&mut search, &ground, &other);
        assert_eq!(current(&search, &other), ("b", 1));
        // Nothing after it in its row: the next row, not a match before it.
        let mut search = begin(2);
        let other = rows(&[
            ("a", &["x", ""]),
            ("b", &["x", ""]),
            ("c", &["", "x"]),
            ("d", &["x"]),
        ]);
        change(&mut search, &ground, &other);
        assert_eq!(current(&search, &other), ("c", 1));
        // The row is gone.
        let mut search = begin(2);
        let other = rows(&[("a", &["x", ""]), ("c", &["", "x"]), ("d", &["x"])]);
        change(&mut search, &ground, &other);
        assert_eq!(current(&search, &other), ("c", 1));
        // Nothing comes after it: the last one.
        let mut search = begin(4);
        let other = rows(&[("a", &["x", ""]), ("c", &["", "x"])]);
        change(&mut search, &ground, &other);
        assert_eq!(current(&search, &other), ("c", 1));
        // Nothing is left.
        change(&mut search, &other, &rows(&[("z", &["y"])]));
        assert_eq!(search.position(), "No matches");
    }

    #[test]
    fn each_occurrence_in_a_text_counts() {
        covers!(UI: "UX-108");
        let mut ground = rows(&[("1", &["aXbxx"]), ("2", &["x"])]);
        ground.1 = true;
        let mut search = Search::default();
        search.seek("x", false);
        run(&mut search, &ground);
        let ranges: Vec<_> = search
            .of_unit(0)
            .map(|(hit, _)| hit.range.clone())
            .collect();
        assert_eq!(ranges, [1..2, 3..4, 4..5]);
        search.go(true);
        search.go(true);
        change(&mut search, &ground.clone(), &ground);
        assert_eq!(search.position(), "3 of 4", "it stays on the occurrence");
    }

    #[test]
    fn a_large_result_is_searched_in_slices_and_no_more_is_kept_than_fits() {
        covers!(UI: "UX-108");
        let row = ("a", vec!["x".repeat(FIND_SLICE_BYTES / 4)]);
        let ground = Rows(vec![row; 40], false);
        let mut search = Search::default();
        search.seek("x", false);
        search.step(&ground);
        assert!(search.is_running());
        assert!(search.count() <= 4, "one slice: {}", search.count());
        assert!(search.position().ends_with("so far"));
        // The user can step through what is there already, and seek something else.
        search.go(true);
        assert!(search.position().starts_with("2 of"));
        search.seek("y", false);
        assert_eq!(search.count(), 0);
        let many = Rows(vec![("a", vec!["x".repeat(FIND_MATCHES / 2)]); 4], true);
        search.seek("x", false);
        run(&mut search, &many);
        assert_eq!(search.count(), FIND_MATCHES);
        assert_eq!(search.position(), "1 of more than 1000000");
        search.seek(&"x".repeat(FIND_TEXT + 1), false);
        assert!(!search.is_running(), "no text can be as long as that");
    }

    #[test]
    fn what_is_searched_for_is_in_no_debug_form() {
        covers!("SEC-091");
        let mut search = Search::default();
        search.seek("private-value", false);
        let ground = rows(&[("a", &["private-value"])]);
        run(&mut search, &ground);
        assert!(!format!("{search:?} {:?}", search.current()).contains("private"));
    }
}
