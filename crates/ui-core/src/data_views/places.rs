//! The places where two texts differ. The common start and end are cut off, and what is between
//! is aligned by the shortest edit script (E. W. Myers, "An O(ND) Difference Algorithm and Its
//! Variations", 1986), within a limit on the work: beyond it all of the middle is one place.

use std::ops::Range;

/// Places with no more equal characters between them than this are one.
const JOINED: usize = 8;
/// The longest edit script that is looked for.
const EDITS: usize = 200;
/// How many characters are compared for it at most.
const WORK: usize = 2_000_000;

/// The ranges in both texts, in characters, where they differ; one of the two may be empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub a: Range<usize>,
    pub b: Range<usize>,
}

/// How many characters both begin with.
pub(super) fn common(a: &[char], b: &[char]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

/// Every place where `a` and `b` differ, in order. The first begins at the first difference and
/// the last ends at the last one.
pub(super) fn places(a: &[char], b: &[char]) -> Vec<Place> {
    let start = common(a, b);
    let (rest_a, rest_b) = (
        a.get(start..).unwrap_or_default(),
        b.get(start..).unwrap_or_default(),
    );
    let ends = rest_a.iter().rev().zip(rest_b.iter().rev());
    let end = ends.take_while(|(a, b)| a == b).count();
    let middle = |text: &[char]| start..text.len().saturating_sub(end);
    let (in_a, in_b) = (middle(a), middle(b));
    if in_a.is_empty() && in_b.is_empty() {
        return Vec::new();
    }
    let part = |text: &'_ [char], range: &Range<usize>| -> Vec<char> {
        text.get(range.clone()).unwrap_or_default().to_vec()
    };
    let (part_a, part_b) = (part(a, &in_a), part(b, &in_b));
    let Some(equal) = alike(&part_a, &part_b) else {
        return vec![Place { a: in_a, b: in_b }];
    };
    // What lies between the runs that both have.
    let mut found: Vec<Place> = Vec::new();
    let (mut at_a, mut at_b) = (0, 0);
    let ends = std::iter::once((part_a.len(), part_b.len(), 0));
    for (run_a, run_b, length) in equal.into_iter().chain(ends) {
        if run_a > at_a || run_b > at_b {
            let place = Place {
                a: start.saturating_add(at_a)..start.saturating_add(run_a),
                b: start.saturating_add(at_b)..start.saturating_add(run_b),
            };
            match found.last_mut() {
                Some(last) if place.a.start.saturating_sub(last.a.end) <= JOINED => {
                    last.a.end = place.a.end;
                    last.b.end = place.b.end;
                }
                _ => found.push(place),
            }
        }
        at_a = run_a.saturating_add(length);
        at_b = run_b.saturating_add(length);
    }
    found
}

/// The runs that `a` and `b` have in common, each with its start in both and its length; none
/// when finding them is too much work.
fn alike(a: &[char], b: &[char]) -> Option<Vec<(usize, usize, usize)>> {
    // `reach` holds, for each diagonal k = x − y, the furthest x that was reached on it. It is
    // kept as it was before each step, to find the way back.
    let width = EDITS.saturating_mul(2).saturating_add(3);
    let of = |k: isize| usize::try_from(k.saturating_add_unsigned(EDITS).saturating_add(1)).ok();
    let get = |reach: &[usize], k: isize| of(k).and_then(|at| reach.get(at).copied()).unwrap_or(0);
    let limit = a.len().saturating_add(b.len()).min(EDITS);
    let mut reach = vec![0_usize; width];
    let mut before = Vec::new();
    let mut work = 0_usize;
    let mut done = false;
    'steps: for d in 0..=limit {
        before.push(reach.clone());
        let edge = isize::try_from(d).ok()?;
        let mut k = edge.saturating_neg();
        while k <= edge {
            let down = goes_down(&reach, k, edge, get);
            let mut x = if down {
                get(&reach, k.saturating_add(1))
            } else {
                get(&reach, k.saturating_sub(1)).saturating_add(1)
            };
            let from = x;
            let y = |x: usize| usize::try_from(isize::try_from(x).ok()?.checked_sub(k)?).ok();
            while let Some(y) = y(x)
                && let (Some(in_a), Some(in_b)) = (a.get(x), b.get(y))
                && in_a == in_b
            {
                x = x.saturating_add(1);
            }
            work = work
                .saturating_add(x.saturating_sub(from))
                .saturating_add(1);
            if let Some(slot) = of(k).and_then(|at| reach.get_mut(at)) {
                *slot = x;
            }
            if x >= a.len() && y(x).is_some_and(|y| y >= b.len()) {
                done = true;
                break 'steps;
            }
            k = k.saturating_add(2);
        }
        if work > WORK {
            return None;
        }
    }
    if !done {
        return None;
    }
    let (mut x, mut y) = (a.len(), b.len());
    let mut runs = Vec::new();
    for (d, reach) in before.iter().enumerate().rev() {
        let edge = isize::try_from(d).ok()?;
        let k = isize::try_from(x)
            .ok()?
            .checked_sub(isize::try_from(y).ok()?)?;
        let (from_x, from_y, start_x) = if d == 0 {
            (0, 0, 0)
        } else {
            let down = goes_down(reach, k, edge, get);
            let last = if down {
                k.saturating_add(1)
            } else {
                k.saturating_sub(1)
            };
            let from = get(reach, last);
            let from_y = usize::try_from(isize::try_from(from).ok()?.checked_sub(last)?).ok()?;
            (
                from,
                from_y,
                if down { from } else { from.saturating_add(1) },
            )
        };
        let length = x.saturating_sub(start_x);
        if length > 0 {
            runs.push((start_x, y.saturating_sub(length), length));
        }
        (x, y) = (from_x, from_y);
    }
    runs.reverse();
    Some(runs)
}

/// Whether the step to diagonal `k` takes a character of the second text.
fn goes_down(
    reach: &[usize],
    k: isize,
    edge: isize,
    get: impl Fn(&[usize], isize) -> usize,
) -> bool {
    k == edge.saturating_neg()
        || (k != edge && get(reach, k.saturating_sub(1)) < get(reach, k.saturating_add(1)))
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::{Place, places};

    fn of(a: &str, b: &str) -> Vec<Place> {
        let chars = |text: &str| text.chars().collect::<Vec<_>>();
        let found = places(&chars(a), &chars(b));
        // What is outside of the places is the same in both.
        let outside = |text: &str, ranges: Vec<std::ops::Range<usize>>| -> String {
            let at = |at: &usize| !ranges.iter().any(|range| range.contains(at));
            let all = text.chars().enumerate();
            all.filter(|(it, _)| at(it)).map(|(_, it)| it).collect()
        };
        assert_eq!(
            outside(a, found.iter().map(|it| it.a.clone()).collect()),
            outside(b, found.iter().map(|it| it.b.clone()).collect()),
        );
        found
    }

    #[test]
    fn are_found_where_the_texts_differ_and_nowhere_else() {
        covers!("UX-114");
        let gap = "equal characters, ".repeat(9);
        let place = |a: std::ops::Range<usize>, b| Place { a, b };
        assert!(of("same", "same").is_empty());
        assert_eq!(of("", "ab"), [place(0..0, 0..2)]);
        assert_eq!(of("ab", ""), [place(0..2, 0..0)]);
        assert_eq!(gap.len(), 162);
        assert_eq!(
            of(&format!("a{gap}b"), &format!("x{gap}y")),
            [place(0..1, 0..1), place(163..164, 163..164)]
        );
        // What was put in shifts what follows, and is still only one place.
        assert_eq!(
            of(&format!("{gap}{gap}z"), &format!("123{gap}{gap}y")),
            [place(0..0, 0..3), place(324..325, 327..328)]
        );
        // Close to one another they are one.
        assert_eq!(of("a-b-c", "x-y-z"), [place(0..5, 0..5)]);
        assert_eq!(of("kitten sitting", "sitting kitten").len(), 1);
        // Nothing in common, and more of it than is aligned.
        let (a, b) = ("a".repeat(5_000), "b".repeat(4_000));
        assert_eq!(of(&a, &b), [place(0..5_000, 0..4_000)]);
    }
}
