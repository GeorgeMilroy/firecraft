//! Find in a data view (UX-108, UX-315): what the find bar holds, how its text matches, and the
//! words "N of M".

use std::ops::Range;

use firecraft_i18n::tr;

use crate::dates::number;

/// What the find bar holds.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FindState {
    /// Whether the bar is open.
    pub open: bool,
    /// The text searched for.
    pub query: String,
    /// Whether case must match.
    pub match_case: bool,
    /// The current match, counted from 0.
    pub current: usize,
    /// Whether the field takes the focus in the next frame.
    pub focus: bool,
}

/// What is searched for is often a value (SEC-091): its length only.
impl std::fmt::Debug for FindState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("find_state"))
            .field(crate::wire!("open"), &self.open)
            .field(crate::wire!("query"), &self.query.len())
            .field(crate::wire!("match_case"), &self.match_case)
            .field(crate::wire!("current"), &self.current)
            .finish_non_exhaustive()
    }
}

impl FindState {
    /// Opens the bar with its field focused (`Mod+F`).
    pub fn open(&mut self) {
        self.open = true;
        self.focus = true;
    }

    /// Steps to the next match of `total`, after the last back to the first.
    pub fn next(&mut self, total: usize) {
        let next = self.current.saturating_add(1);
        self.current = if next >= total { 0 } else { next };
    }

    /// Steps to the previous match of `total`, before the first to the last.
    pub fn previous(&mut self, total: usize) {
        self.current = match (total, self.current) {
            (0, _) => 0,
            (_, 0) => total.saturating_sub(1),
            (_, current) => current.saturating_sub(1).min(total.saturating_sub(1)),
        };
    }
}

/// What happened in the bar this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindEvents {
    /// The text or Match case changed: the view finds again, from the first match.
    pub changed: bool,
    /// The current match moved.
    pub moved: bool,
    /// The bar closed.
    pub closed: bool,
}

/// `character` without its case, always one for one: so what is found is found at the same place
/// of the text as it was written, and every view finds the same.
fn folded(character: char) -> char {
    if character.is_ascii() {
        return character.to_ascii_lowercase();
    }
    // Some letters have two small forms, such as the sigma that ends a word, and one capital.
    let mut capital = character.to_uppercase();
    let capital = match (capital.next(), capital.next()) {
        (Some(one), None) => one,
        _ => character,
    };
    // A dot that a small letter is written with besides is left out.
    capital.to_lowercase().next().unwrap_or(character)
}

/// How far a text was searched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reached {
    /// The byte that is read next.
    pub at: usize,
    /// How many characters of the needle stand before it.
    held: usize,
}

/// A text to search for. Every character of what is searched is read once, however much of the
/// needle comes again and again in it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Needle {
    characters: Vec<char>,
    /// For each count of characters that match, how many of them still do when the next does not.
    fallback: Vec<usize>,
    match_case: bool,
}

/// What is searched for is often a value (SEC-091): its length only.
impl std::fmt::Debug for Needle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple(crate::wire!("needle"))
            .field(&self.characters.len())
            .finish()
    }
}

impl Needle {
    #[must_use]
    pub fn new(query: &str, match_case: bool) -> Self {
        let mut needle = Self {
            characters: Vec::new(),
            fallback: vec![0],
            match_case,
        };
        needle.characters = query.chars().map(|it| needle.fold(it)).collect();
        let mut held = 0;
        for at in 1..needle.characters.len() {
            if let Some(&character) = needle.characters.get(at) {
                held = needle.after(held, character);
                needle.fallback.push(held);
            }
        }
        needle
    }

    fn fold(&self, character: char) -> char {
        if self.match_case {
            character
        } else {
            folded(character)
        }
    }

    /// How many characters match once `character` came after `held` of them.
    fn after(&self, mut held: usize, character: char) -> usize {
        loop {
            if self.characters.get(held) == Some(&character) {
                return held.saturating_add(1);
            }
            let Some(shorter) = held.checked_sub(1) else {
                return 0;
            };
            held = self.fallback.get(shorter).copied().unwrap_or(0);
        }
    }

    /// The next place in `text` after what was `reached`, reading no further than byte `until`,
    /// or the character that it is in. None when there is no other before it.
    pub fn next(&self, text: &str, reached: &mut Reached, until: usize) -> Option<Range<usize>> {
        let count = self.characters.len();
        if count == 0 {
            reached.at = text.len();
            return None;
        }
        for character in text.get(reached.at..).unwrap_or_default().chars() {
            if reached.at >= until {
                return None;
            }
            reached.at = reached.at.saturating_add(character.len_utf8());
            reached.held = self.after(reached.held, self.fold(character));
            if reached.held == count {
                reached.held = 0;
                let found = text.get(..reached.at).unwrap_or_default();
                let mut characters = found.char_indices().rev();
                let from = characters.nth(count.saturating_sub(1));
                return Some(from.map_or(0, |(from, _)| from)..reached.at);
            }
        }
        None
    }

    /// Every place in `text`, none over another.
    #[must_use]
    pub fn places(&self, text: &str) -> Vec<Range<usize>> {
        let mut reached = Reached::default();
        std::iter::from_fn(|| self.next(text, &mut reached, text.len())).collect()
    }
}

/// Whether `text` holds `query`: ignoring case unless `match_case`. An empty query matches
/// nothing.
#[must_use]
pub fn matches(text: &str, query: &str, match_case: bool) -> bool {
    let needle = Needle::new(query, match_case);
    needle
        .next(text, &mut Reached::default(), text.len())
        .is_some()
}

/// The words "N of M" of the bar, or that nothing matches.
#[must_use]
pub fn position_text(state: &FindState, total: usize) -> String {
    if total == 0 {
        tr!("No matches")
    } else {
        tr!(
            "{current} of {total}",
            current = number(state.current.saturating_add(1)),
            total = number(total)
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use firecraft_testkit::covers;

    use super::{Needle, Reached, matches};

    fn places(text: &str, query: &str, match_case: bool) -> Vec<(usize, usize)> {
        let places = Needle::new(query, match_case).places(text);
        assert_eq!(!places.is_empty(), matches(text, query, match_case));
        places
            .iter()
            .map(|place| (place.start, place.end))
            .collect()
    }

    #[test]
    fn a_text_is_found_the_same_way_wherever_it_is_searched() {
        covers!(UI: "UX-108");
        for (text, query, found) in [
            ("Lisbon lisbon", "LISBON", vec![(0, 6), (7, 13)]),
            ("ΣΟΦΟΣΑ", "ΣΟΦΟΣ", vec![(0, 10)]),
            ("σοφος", "ΣΟΦΟΣ", vec![(0, 10)]),
            ("İstanbul", "istanbul", vec![(0, 9)]),
            ("İstanbul", "i", vec![(0, 2)]),
            // One sign of three bytes is a small letter of one.
            ("5 \u{212a} k", "k", vec![(2, 5), (6, 7)]),
            ("Straße", "STRASSE", vec![]),
            ("aaaa", "aa", vec![(0, 2), (2, 4)]),
            ("aabaabaaa", "aabaaa", vec![(3, 9)]),
            ("", "a", vec![]),
            ("a", "", vec![]),
        ] {
            assert_eq!(places(text, query, false), found, "{query} in {text}");
        }
        assert_eq!(places("aA", "A", true), [(1, 2)]);
        assert!(places("ΣΟΦΟΣΑ", "σ", true).is_empty());
    }

    #[test]
    fn a_text_is_searched_on_from_where_it_was_left() {
        covers!(UI: "UX-108");
        let text = "xaabaabaaax";
        let whole = places(text, "aabaaa", false);
        let needle = Needle::new("aabaaa", false);
        for part in 1..text.len() {
            let mut reached = Reached::default();
            let mut found = Vec::new();
            for until in (part..).step_by(part) {
                if reached.at >= text.len() {
                    break;
                }
                while let Some(place) = needle.next(text, &mut reached, until) {
                    found.push((place.start, place.end));
                }
                assert!(reached.at <= until);
            }
            assert_eq!(found, whole, "{part} at a time");
        }
    }

    #[test]
    fn a_long_line_that_nearly_matches_everywhere_takes_no_longer() {
        covers!(UI: "UX-108");
        let text = "0".repeat(1 << 20);
        let query = format!("{}1", "0".repeat(999));
        let begun = Instant::now();
        assert!(!matches(&text, &query, false));
        // Reading every place for itself takes many times as long.
        assert!(
            begun.elapsed() < Duration::from_millis(1500),
            "{:?}",
            begun.elapsed()
        );
    }
}
