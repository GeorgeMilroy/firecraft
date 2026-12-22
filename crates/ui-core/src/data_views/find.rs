//! Find in a data view (UX-108, UX-315): what the find bar holds, how its text matches, and the
//! words "N of M".

use firecraft_i18n::tr;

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

/// Whether `text` holds `query`: ignoring case unless `match_case`. An empty query matches
/// nothing.
#[must_use]
pub fn matches(text: &str, query: &str, match_case: bool) -> bool {
    if query.is_empty() {
        return false;
    }
    if match_case {
        text.contains(query)
    } else {
        text.to_lowercase().contains(&query.to_lowercase())
    }
}

/// The words "N of M" of the bar, or that nothing matches.
#[must_use]
pub fn position_text(state: &FindState, total: usize) -> String {
    if total == 0 {
        tr!("No matches")
    } else {
        tr!(
            "{current} of {total}",
            current = state.current.saturating_add(1).to_string(),
            total = total.to_string()
        )
    }
}
