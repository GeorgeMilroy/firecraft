//! The command palette's sources, and how well what is typed matches an entry (UX-025).

use crate::tokens::palette::{KIND_ONLY, LATE_START, RUN, WORD_START};

/// Where the palette's entries come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The actions available in the current context, with their shortcuts.
    Commands,
    /// The open tabs.
    Tabs,
    /// The saved connections.
    Connections,
    /// The settings.
    Settings,
}

/// The sources of this version, in the order their entries are listed. The known resources of
/// every connection (UX-316) and saved queries join them in later milestones.
pub const SOURCES: [Source; 4] = [
    Source::Commands,
    Source::Tabs,
    Source::Connections,
    Source::Settings,
];

/// How well `query` matches `text`, or `None` when it does not: every character of the query
/// in order, ignoring case. Characters that follow each other, and a match at the start of a
/// word, score higher; so does a match that starts earlier.
#[must_use]
pub fn fuzzy(query: &str, text: &str) -> Option<i32> {
    let wanted: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if wanted.is_empty() {
        return Some(0);
    }
    let mut score = 0_i32;
    let mut next = 0_usize;
    let mut previous: Option<usize> = None;
    let mut before = ' ';
    for (index, c) in text.chars().enumerate() {
        let Some(&want) = wanted.get(next) else {
            break;
        };
        if c.to_lowercase().eq(core::iter::once(want)) {
            score = score.saturating_add(1);
            if previous.is_some_and(|at| at.saturating_add(1) == index) {
                score = score.saturating_add(RUN);
            }
            if !before.is_alphanumeric() {
                score = score.saturating_add(WORD_START);
            }
            if next == 0 {
                let late = index.min(LATE_START);
                score = score.saturating_sub(i32::try_from(late).unwrap_or(i32::MAX));
            }
            previous = Some(index);
            next = next.saturating_add(1);
        }
        before = c;
    }
    (next == wanted.len()).then_some(score)
}

/// The entries that match `query`: those used lately first, in the order `recency` gives them, and
/// the rest by how well they match and then in the order given. `words` are an entry's name and
/// its kind; a match in the kind alone counts for less.
#[must_use]
pub fn in_order<T>(
    entries: Vec<T>,
    query: &str,
    words: impl Fn(&T) -> (&str, &str),
    recency: impl Fn(&T) -> Option<usize>,
) -> Vec<T> {
    let mut found: Vec<(usize, i32, T)> = entries
        .into_iter()
        .filter_map(|entry| {
            let (name, kind) = words(&entry);
            let score = fuzzy(query, name)
                .into_iter()
                .chain(fuzzy(query, kind).map(|score| score.saturating_sub(KIND_ONLY)))
                .max()?;
            Some((recency(&entry).unwrap_or(usize::MAX), score, entry))
        })
        .collect();
    // The sort keeps the order of equals.
    found.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    found.into_iter().map(|(_, _, entry)| entry).collect()
}

#[cfg(test)]
mod tests {
    use super::{fuzzy, in_order};

    #[test]
    fn a_query_matches_its_characters_in_order_whatever_the_case() {
        firecraft_testkit::covers!("UX-025");
        for query in ["stgs", "OPSET", "open settings", "sett", "ngs"] {
            assert!(fuzzy(query, "Open Settings").is_some(), "{query}");
        }
        // The same characters in another order, and one that is not there.
        assert_eq!(fuzzy("gnittes", "Open Settings"), None);
        assert_eq!(fuzzy("x", "Open Settings"), None);
        // Nothing typed matches everything alike.
        assert_eq!(fuzzy("", "anything"), Some(0));
    }

    #[test]
    fn closer_and_earlier_matches_rank_higher() {
        firecraft_testkit::covers!("UX-025");
        assert!(fuzzy("set", "Settings") > fuzzy("set", "Show every tab"));
        assert!(fuzzy("th", "Theme") > fuzzy("th", "Go to the shop"));
        // The same letters together and apart, and at the start of a word and within one.
        assert!(fuzzy("ab", "xab") > fuzzy("ab", "xaxb"));
        assert!(fuzzy("b", "a b") > fuzzy("b", "aab"));
    }

    #[test]
    fn what_was_used_lately_ranks_first_and_only_where_it_matches() {
        firecraft_testkit::covers!("UX-025");
        let entries = vec![
            ("Settings", "Command"),
            ("Shop, live", "Connection"),
            ("Reset", "Command"),
            ("Home", "Command"),
        ];
        let lately = |entry: &(&str, &str)| match entry.0 {
            "Home" => Some(0),
            "Reset" => Some(1),
            _ => None,
        };
        let names = |query: &str| -> Vec<&str> {
            in_order(entries.clone(), query, |entry| *entry, lately)
                .into_iter()
                .map(|(name, _)| name)
                .collect()
        };
        assert_eq!(names(""), ["Home", "Reset", "Settings", "Shop, live"]);
        // Home was used last, and does not match.
        assert_eq!(names("set"), ["Reset", "Settings"]);
        // A match in the kind alone counts, and for less than one in the name.
        assert_eq!(names("connection"), ["Shop, live"]);
    }
}
