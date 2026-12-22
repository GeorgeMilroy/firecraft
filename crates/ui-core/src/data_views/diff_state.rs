//! A comparison and how it is viewed (UX-114): the differences, the current one, and the rows
//! either layout sets them out in. Nothing here draws.

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Map};

use super::diff::{ChangeKind, Hunk, Line, LineKind, RecordDiff, diff_fields, diff_lines, hunks};
use super::settings::DisplaySettings;
use super::value::inert;
use crate::dates::SystemTime;

/// How the two versions are set out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DiffLayout {
    /// The first version on the left, the second on the right.
    #[default]
    SideBySide,
    /// One column: a removed line above the line added in its place.
    Inline,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Record(RecordDiff),
    Text { lines: Vec<Line>, hunks: Vec<Hunk> },
}

/// A comparison and how it is viewed: what the caller keeps while the view is open.
#[derive(Clone, Debug, PartialEq)]
pub struct DiffState {
    /// Side by side or inline; the user's choice.
    pub layout: DiffLayout,
    pub content: Content,
    pub current: usize,
    /// Scroll to the current difference in the next frame.
    pub reveal: bool,
}

impl DiffState {
    /// Two versions of a record's fields; `None` is a version that does not exist.
    #[must_use]
    pub fn records(before: Option<&Map>, after: Option<&Map>) -> Self {
        Self::of(Content::Record(diff_fields(before, after)))
    }

    /// Two texts, compared line by line.
    #[must_use]
    pub fn texts(before: &str, after: &str) -> Self {
        let lines = diff_lines(before, after);
        let hunks = hunks(&lines);
        Self::of(Content::Text { lines, hunks })
    }

    pub fn of(content: Content) -> Self {
        Self {
            layout: DiffLayout::default(),
            content,
            current: 0,
            reveal: false,
        }
    }

    /// The comparison of two records, when this compares records.
    #[must_use]
    pub fn record(&self) -> Option<&RecordDiff> {
        match &self.content {
            Content::Record(diff) => Some(diff),
            Content::Text { .. } => None,
        }
    }

    /// The comparison of two texts, when this compares texts.
    #[must_use]
    pub fn lines(&self) -> Option<&[Line]> {
        match &self.content {
            Content::Text { lines, .. } => Some(lines),
            Content::Record(_) => None,
        }
    }

    /// How many differences there are.
    #[must_use]
    pub fn count(&self) -> usize {
        match &self.content {
            Content::Record(diff) => diff.changes.len(),
            Content::Text { hunks, .. } => hunks.len(),
        }
    }

    /// The current difference, from 0.
    #[must_use]
    pub const fn current(&self) -> usize {
        self.current
    }

    /// Steps to the next difference, after the last back to the first.
    pub fn next(&mut self) {
        let next = self.current.saturating_add(1);
        self.current = if next >= self.count() { 0 } else { next };
        self.reveal = true;
    }

    /// Steps to the previous difference, before the first to the last.
    pub fn previous(&mut self) {
        self.current = match self.current {
            0 => self.count().saturating_sub(1),
            current => current.saturating_sub(1),
        };
        self.reveal = true;
    }

    /// The kind and path of difference `index`, as assistive technology is told it.
    pub fn said(&self, index: usize) -> Option<String> {
        match &self.content {
            Content::Record(diff) => diff
                .changes
                .get(index)
                .map(|change| change_label(change.kind, &inert(&change.path.text()).0)),
            Content::Text { lines, hunks } => hunks.get(index).map(|hunk| {
                let line = lines
                    .get(hunk.start)
                    .and_then(|line| line.after.or(line.before))
                    .unwrap_or(0);
                change_label(hunk.kind, &tr!("line {number}", number = line.to_string()))
            }),
        }
    }
}

/// "Added: path", "Removed: path" or "Changed: path".
pub fn change_label(kind: ChangeKind, path: &str) -> String {
    match kind {
        ChangeKind::Added => tr!("Added: {path}", path = path),
        ChangeKind::Removed => tr!("Removed: {path}", path = path),
        ChangeKind::Changed => tr!("Changed: {path}", path = path),
    }
}

/// What the view is told each frame.
#[derive(Clone, Copy)]
pub struct DiffInput<'a> {
    /// What is compared, the name of the view (for example, "Changes to users/ada").
    pub label: &'a str,
    /// The first version's name (for example, "As read").
    pub before_label: &'a str,
    /// The second version's name (for example, "Your changes").
    pub after_label: &'a str,
    pub settings: &'a DisplaySettings,
    pub this: &'a DatabaseName,
    pub system: Option<&'a SystemTime>,
}

/// The labels may name a document (SEC-091).
impl std::fmt::Debug for DiffInput<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("diff_input"))
            .field(crate::wire!("label"), &self.label.len())
            .finish_non_exhaustive()
    }
}

/// One row the body draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// A record's change on one row: path, the first value and the second.
    Change(usize),
    /// The heading row of an inline change: its mark and path.
    ChangeHead(usize),
    /// The first value of an inline change.
    ChangeBefore(usize),
    /// The second value of an inline change.
    ChangeAfter(usize),
    /// A text's lines side by side: the first text's line and the second's.
    Pair(Option<usize>, Option<usize>),
    /// A text's line, inline.
    Single(usize),
}

/// The rows of the body, in order.
pub fn rows(state: &DiffState, layout: DiffLayout) -> Vec<Row> {
    match (&state.content, layout) {
        (Content::Record(diff), DiffLayout::SideBySide) => {
            (0..diff.changes.len()).map(Row::Change).collect()
        }
        (Content::Record(diff), DiffLayout::Inline) => {
            let mut rows = Vec::new();
            for (index, change) in diff.changes.iter().enumerate() {
                rows.push(Row::ChangeHead(index));
                if change.before.is_some() {
                    rows.push(Row::ChangeBefore(index));
                }
                if change.after.is_some() {
                    rows.push(Row::ChangeAfter(index));
                }
            }
            rows
        }
        (Content::Text { lines, .. }, DiffLayout::Inline) => {
            (0..lines.len()).map(Row::Single).collect()
        }
        (Content::Text { lines, .. }, DiffLayout::SideBySide) => pairs(lines),
    }
}

/// A text's lines side by side: a same line on both sides, and in a run of changed lines the
/// removed ones on the left beside the added ones on the right.
pub fn pairs(lines: &[Line]) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut removed = Vec::new();
    let mut added = Vec::new();
    let flush = |rows: &mut Vec<Row>, removed: &mut Vec<usize>, added: &mut Vec<usize>| {
        let count = removed.len().max(added.len());
        for at in 0..count {
            rows.push(Row::Pair(removed.get(at).copied(), added.get(at).copied()));
        }
        removed.clear();
        added.clear();
    };
    for (index, line) in lines.iter().enumerate() {
        match line.kind {
            LineKind::Same => {
                flush(&mut rows, &mut removed, &mut added);
                rows.push(Row::Pair(Some(index), Some(index)));
            }
            LineKind::Removed => removed.push(index),
            LineKind::Added => added.push(index),
        }
    }
    flush(&mut rows, &mut removed, &mut added);
    rows
}

/// The first and last row of the current difference.
pub fn current_rows(state: &DiffState, rows: &[Row]) -> Option<(usize, usize)> {
    let current = state.current;
    let hunk = match &state.content {
        Content::Text { hunks, .. } => hunks.get(current).copied(),
        Content::Record(_) => None,
    };
    let belongs = |row: &Row| match *row {
        Row::Change(index)
        | Row::ChangeHead(index)
        | Row::ChangeBefore(index)
        | Row::ChangeAfter(index) => index == current,
        Row::Single(line) => hunk.is_some_and(|hunk| (hunk.start..hunk.end).contains(&line)),
        Row::Pair(left, right) => hunk.is_some_and(|hunk| {
            [left, right]
                .into_iter()
                .flatten()
                .any(|line| (hunk.start..hunk.end).contains(&line))
        }),
    };
    let first = rows.iter().position(belongs)?;
    let last = rows.iter().rposition(belongs)?;
    Some((first, last))
}

pub const fn line_change(kind: LineKind) -> Option<ChangeKind> {
    match kind {
        LineKind::Same => None,
        LineKind::Added => Some(ChangeKind::Added),
        LineKind::Removed => Some(ChangeKind::Removed),
    }
}
