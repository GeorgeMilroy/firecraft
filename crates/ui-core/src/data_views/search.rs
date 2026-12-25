//! Find (UX-108): searching what a view shows of all that is loaded, a slice at a time, so that
//! no frame waits for it. The matches are counted as they are found. The current one is known by
//! what it is in, so that it stays there when rows come or change places.

use std::collections::VecDeque;
use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use firecraft_i18n::tr;

use super::find::{Needle, Reached};
use crate::dates::number;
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
    /// Which one it was of those in its part.
    nth: usize,
    /// The first match after its part, once its unit was seen; none in the unit while the part
    /// was not passed.
    after_part: Option<usize>,
    /// Its unit is there.
    met: bool,
    /// The first match from where its unit was.
    after_unit: Option<usize>,
}

/// The unit that is being searched.
#[derive(Default)]
struct Begun {
    /// Where its matches begin.
    first: usize,
    /// It is the one that the match of before is in.
    of_sought: bool,
    /// Where the matches of the part begin that the match of before is in.
    part_from: Option<usize>,
    /// The parts that are not searched yet, and how far the first of them was.
    left: VecDeque<(u64, String)>,
    reached: Reached,
}

/// See the module documentation.
#[derive(Default)]
pub struct Search {
    query: String,
    match_case: bool,
    needle: Needle,
    hits: Vec<Hit>,
    /// The unit that is searched next, or now.
    next: usize,
    begun: Option<Begun>,
    ended: bool,
    /// There are more matches than are kept.
    cut: bool,
    current: Option<usize>,
    sought: Option<Sought>,
    /// The steps that the user asked for while the current match was sought: forward, and back.
    owed: [usize; 2],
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
        self.needle = Needle::new(query, match_case);
        self.elsewhere();
        self.reveal = true;
        true
    }

    /// Searches something else for the same text. What is in view stays.
    pub fn elsewhere(&mut self) {
        self.clear();
        self.sought = None;
        self.owed = [0, 0];
        self.reveal = false;
    }

    /// What is searched changed, `before` it or its order: the current match is looked for again.
    pub fn again(&mut self, identity: Option<u64>) {
        if let Some(sought) = self.sought_now(identity) {
            self.sought = Some(sought);
        } else if let Some(sought) = &mut self.sought {
            // It changed once more before the match was found.
            sought.after_part = None;
            sought.after_unit = None;
            sought.met = false;
        }
        self.clear();
    }

    /// The same, where the units before `from` are as they were: what was found in them stays, and
    /// only what comes after them is searched.
    pub fn again_from(&mut self, from: usize, identity: Option<u64>) {
        let begins = self.next == from && self.begun.is_some();
        let passed = self.next > from || begins;
        // The match that is sought may have been passed.
        if from == 0 || self.query.is_empty() || (passed && self.sought.is_some()) {
            self.again(identity);
            return;
        }
        if passed {
            let stay = self.hits.partition_point(|hit| hit.unit < from);
            if self.current.is_some_and(|at| at >= stay) {
                self.sought = self.sought_now(identity);
                self.current = None;
            }
            self.hits.truncate(stay);
            self.next = from;
            self.begun = None;
            self.cut = false;
        }
        self.ended &= self.cut;
    }

    /// The current match, to be sought in what is shown next.
    fn sought_now(&self, identity: Option<u64>) -> Option<Sought> {
        let (at, hit, identity) = (self.current?, self.current()?, identity?);
        let before = self.hits.iter().take(at).rev();
        let same = before.take_while(|it| it.unit == hit.unit && it.part == hit.part);
        Some(Sought {
            unit: hit.unit,
            identity,
            part: hit.part,
            nth: same.count(),
            after_part: None,
            met: false,
            after_unit: None,
        })
    }

    fn clear(&mut self) {
        self.hits = Vec::new();
        self.next = 0;
        self.begun = None;
        self.ended = self.query.is_empty();
        self.cut = false;
        self.current = None;
    }

    /// Whether there is more to search.
    #[must_use]
    pub const fn is_running(&self) -> bool {
        !self.ended
    }

    /// Searches the next slice of `ground`, which may end within a long text.
    pub fn step(&mut self, ground: &dyn Ground) {
        let mut spent = 0_usize;
        while !self.ended && spent < FIND_SLICE_BYTES {
            let begun = self.begun.take();
            if begun.is_none() && (self.next >= ground.count() || self.cut) {
                self.end();
                return;
            }
            let unit = self.next;
            let each = ground.counts_occurrences();
            let mut begun = begun.unwrap_or_else(|| {
                let sought = self.sought.as_ref();
                let of_sought = sought.is_some_and(|it| ground.identity(unit) == it.identity);
                let mut begun = Begun {
                    first: self.hits.len(),
                    of_sought,
                    ..Begun::default()
                };
                spent = spent.saturating_add(FIND_PART_BYTES);
                ground.visit(unit, &mut |part, text| {
                    if !begun.left.is_empty()
                        || !self.read(&mut begun, part, text, each, &mut spent)
                    {
                        begun.left.push_back((part, text.to_owned()));
                    }
                });
                begun
            });
            while spent < FIND_SLICE_BYTES
                && let Some((part, text)) = begun.left.pop_front()
            {
                if !self.read(&mut begun, part, &text, each, &mut spent) {
                    begun.left.push_front((part, text));
                }
            }
            if !begun.left.is_empty() {
                self.begun = Some(begun);
                return;
            }
            self.follow(unit, begun.first, begun.of_sought, begun.part_from);
            self.next = unit.saturating_add(1);
            self.settle();
        }
    }

    /// Searches a part of the unit that is `begun` from where it was left, as far as the slice
    /// goes. Whether it was searched to its end.
    fn read(
        &mut self,
        begun: &mut Begun,
        part: u64,
        text: &str,
        each: bool,
        spent: &mut usize,
    ) -> bool {
        let from = begun.reached.at;
        let until = from.saturating_add(FIND_SLICE_BYTES.saturating_sub(*spent));
        let is_sought = |sought: &Sought| sought.part == part;
        if from == 0 && begun.of_sought && self.sought.as_ref().is_some_and(is_sought) {
            begun.part_from = Some(self.hits.len());
        }
        let mut ended = false;
        while !self.cut
            && !ended
            && let Some(range) = self.needle.next(text, &mut begun.reached, until)
        {
            if self.hits.len() == FIND_MATCHES {
                self.cut = true;
                break;
            }
            // One is enough when the part as a whole is the match.
            ended = !each;
            let range = if each { range } else { Range::default() };
            let unit = self.next;
            self.hits.push(Hit { unit, part, range });
        }
        // Writing the text took its time too, read to its end or not.
        let to = if ended { text.len() } else { begun.reached.at };
        let read = to.saturating_sub(from);
        *spent = spent.saturating_add(read).saturating_add(FIND_PART_BYTES);
        if ended || self.cut || begun.reached.at >= text.len() {
            begun.reached = Reached::default();
            return true;
        }
        false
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
            let part = self.hits.iter().skip(from);
            let in_part = part.take_while(|hit| hit.unit == unit && hit.part == sought.part);
            let in_part = in_part.count();
            if sought.nth < in_part {
                self.current = Some(from.saturating_add(sought.nth));
                self.sought = None;
                return;
            }
            let after = from.saturating_add(in_part);
            sought.after_part = (after < count).then_some(after);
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
        self.settle();
    }

    /// Takes the steps that were asked for before the current match was found again, once it is
    /// known where they lead.
    fn settle(&mut self) {
        let [forward, back] = self.owed;
        if forward == back {
            self.owed = [0, 0];
        }
        let Some(at) = self.current.filter(|_| self.sought.is_none()) else {
            return;
        };
        let count = self.hits.len();
        let known = at >= back && at.saturating_add(forward) < count;
        if !known && !self.ended {
            return;
        }
        // Round and round, as single steps go.
        let turns = |steps: usize| steps.checked_rem(count).unwrap_or(0);
        let ahead = turns(forward).saturating_add(count.saturating_sub(turns(back)));
        self.current = Some(turns(at.saturating_add(ahead)));
        self.owed = [0, 0];
    }

    /// Goes to the next match, after the last back to the first, or to the one before.
    pub fn go(&mut self, forward: bool) {
        if self.sought.is_some() || self.owed != [0, 0] {
            let [ahead, back] = &mut self.owed;
            let steps = if forward { ahead } else { back };
            *steps = steps.saturating_add(1);
            self.reveal = true;
            self.settle();
            return;
        }
        let Some(last) = self.hits.len().checked_sub(1) else {
            return;
        };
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
        if !self.reveal || self.owed != [0, 0] {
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
        let at = number(at.saturating_add(1));
        let total = number(total);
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
    fn the_current_match_stays_on_its_occurrence_when_the_text_before_it_changes() {
        covers!(UI: "UX-108");
        let text = |lines: &[(&'static str, &[&str])]| {
            let mut ground = rows(lines);
            ground.1 = true;
            ground
        };
        let ground = text(&[("1", &["x x x"]), ("2", &["x"])]);
        let mut search = Search::default();
        search.seek("x", false);
        run(&mut search, &ground);
        search.go(true);
        // The second of its line, though another place holds the first now.
        let other = text(&[("0", &["x"]), ("1", &["now x x x"]), ("2", &["x"])]);
        change(&mut search, &ground, &other);
        assert_eq!(search.position(), "3 of 5");
        // There is no second one any more: the next after it.
        let fewer = text(&[("0", &["x"]), ("1", &["x"]), ("2", &["x"])]);
        change(&mut search, &other, &fewer);
        assert_eq!(current(&search, &fewer), ("2", 0));
    }

    #[test]
    fn a_step_asked_for_while_the_match_is_sought_is_taken_from_it() {
        covers!(UI: "UX-108");
        let names = ["a", "b", "c", "d", "e"];
        let filler = "y".repeat(FIND_SLICE_BYTES);
        let row = |name: &&'static str| (*name, vec!["x".to_owned(), filler.clone()]);
        let ground = Rows(names.iter().map(row).collect(), false);
        let begin = || {
            let mut search = Search::default();
            search.seek("x", false);
            run(&mut search, &ground);
            (0..3).for_each(|_| search.go(true));
            let _ = search.to_reveal();
            search.again(Some(ground.identity(3)));
            search.step(&ground);
            assert!(search.is_running() && search.current().is_none());
            search
        };
        for (steps, name, at) in [
            (vec![true], "e", "5 of 5"),
            (vec![false], "c", "3 of 5"),
            (vec![true, true], "a", "1 of 5"),
            (vec![false, false, false, false], "e", "5 of 5"),
            (vec![true, false], "d", "4 of 5"),
        ] {
            let mut search = begin();
            for forward in steps {
                search.go(forward);
                assert!(search.to_reveal().is_none(), "it is not known where to");
            }
            run(&mut search, &ground);
            assert_eq!(current(&search, &ground), (name, 0));
            assert_eq!(search.position(), at);
            assert!(search.to_reveal().is_some());
        }
    }

    #[test]
    fn a_slice_ends_within_a_long_text() {
        covers!(UI: "UX-108");
        let long = format!("{}needle", "hay ".repeat(FIND_SLICE_BYTES));
        for each in [false, true] {
            let ground = Rows(vec![("a", vec![long.clone(), "needle".to_owned()])], each);
            let mut search = Search::default();
            search.seek("needle", false);
            let mut slices = 0_usize;
            while search.is_running() {
                search.step(&ground);
                slices = slices.saturating_add(1);
            }
            assert!(slices >= 4, "{slices}");
            assert_eq!(places(&search, &ground), [("a", 0), ("a", 1)]);
        }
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
    fn what_comes_at_the_end_is_searched_alone_and_the_current_match_stays() {
        covers!(UI: "UX-108");
        /// Rows, with a note of those that were searched.
        struct Read(Rows, std::cell::RefCell<Vec<usize>>);
        impl Ground for Read {
            fn count(&self) -> usize {
                self.0.count()
            }
            fn identity(&self, unit: usize) -> u64 {
                self.0.identity(unit)
            }
            fn visit(&self, unit: usize, visit: &mut dyn FnMut(u64, &str)) {
                self.1.borrow_mut().push(unit);
                self.0.visit(unit, visit);
            }
        }
        let names = ["a", "b", "c", "d", "e", "f"];
        let of = |count: usize| {
            let row = |name: &&'static str| (*name, vec!["x".to_owned()]);
            let rows = Rows(names.iter().take(count).map(row).collect(), false);
            Read(rows, Default::default())
        };
        let whole = |search: &mut Search, ground: &Read| {
            while search.is_running() {
                search.step(ground);
            }
        };
        let before = of(4);
        let mut search = Search::default();
        search.seek("x", false);
        whole(&mut search, &before);
        search.go(true);
        let _ = search.to_reveal();
        // At its end.
        let after = of(6);
        search.again_from(4, Some(before.identity(1)));
        assert_eq!(search.position(), "2 of 4 so far");
        whole(&mut search, &after);
        assert_eq!(*after.1.borrow(), [4, 5]);
        assert_eq!(search.position(), "2 of 6");
        assert!(search.to_reveal().is_none(), "the view does not move");
        // From within, after the current match and before it.
        for (from, read) in [
            (3, vec![3, 4, 5]),
            (1, vec![1, 2, 3, 4, 5]),
            (0, vec![0, 1, 2, 3, 4, 5]),
        ] {
            let again = of(6);
            search.again_from(from, Some(again.identity(1)));
            whole(&mut search, &again);
            assert_eq!(*again.1.borrow(), read);
            assert_eq!(current(&search, &again.0), ("b", 0));
            assert_eq!(search.position(), "2 of 6");
        }
        // It is gone, and what was sought is sought further when more comes meanwhile.
        let other = rows(&[("a", &["x"]), ("z", &["x"]), ("c", &["x"])]);
        search.again_from(1, Some(after.identity(1)));
        search.again_from(1, None);
        run(&mut search, &other);
        assert_eq!(current(&search, &other), ("z", 0));
        assert_eq!(search.position(), "2 of 3");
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
