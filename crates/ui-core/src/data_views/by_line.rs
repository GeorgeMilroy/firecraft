//! Two versions of a record compared line by line, as Typed JSON (UX-114): which lines are drawn
//! in either layout, with a few that are the same around each difference, and what is shown of a
//! line that is too long to show whole.

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Map};

use super::diff::{ChangeKind, Line, LineKind, diff_lines, hunks};
use super::diff_state::{Content, DiffLayout, DiffState, Row, change_label, current_rows, rows};
use super::json::fields_text;
use crate::dates::number;
use crate::tokens::data::{DIFF_LINE_BEFORE, DIFF_LINE_SHOWN, DIFF_LINES_AROUND};

/// What is drawn below one another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Row(Row),
    /// So many lines that are the same are left out here.
    Same(usize),
}

/// What is shown of a line.
#[derive(Clone, PartialEq, Eq)]
pub struct Shown {
    /// How many characters are left out before and after it.
    pub left: [usize; 2],
    pub text: String,
}

/// See the module documentation. The lines are the project's data: it has no `Debug` (SEC-091).
pub struct ByLine {
    state: DiffState,
    /// Where what is shown of a line begins, for those that are long.
    starts: Vec<(usize, usize)>,
    pieces: Vec<Piece>,
    layout: DiffLayout,
}

impl ByLine {
    /// Compares the texts of two versions; `None` is one that does not exist, and has no line.
    #[must_use]
    pub fn of(before: Option<&Map>, after: Option<&Map>, this: &DatabaseName) -> Self {
        let text = |fields: Option<&Map>| fields.map(|fields| fields_text(fields, this));
        let (left, right) = (text(before), text(after));
        let mut lines = diff_lines(
            left.as_deref().unwrap_or_default(),
            right.as_deref().unwrap_or_default(),
        );
        // A text without a character has one line, and a version that does not exist has none.
        lines.retain(|line| match line.kind {
            LineKind::Same => before.is_some() || after.is_some(),
            LineKind::Removed => before.is_some(),
            LineKind::Added => after.is_some(),
        });
        let hunks = hunks(&lines);
        let mut compared = Self {
            starts: starts(&lines),
            state: DiffState::of(Content::Text { lines, hunks }),
            pieces: Vec::new(),
            layout: DiffLayout::Inline,
        };
        compared.arrange();
        compared
    }

    /// Sets the lines out in `layout`.
    pub fn set_layout(&mut self, layout: DiffLayout) {
        if self.layout != layout {
            self.layout = layout;
            self.arrange();
        }
    }

    fn arrange(&mut self) {
        let all = rows(&self.state, self.layout);
        let lines = self.lines();
        let differs = |row: &Row| match *row {
            Row::Pair(left, right) => left != right,
            Row::Single(at) => lines.get(at).is_some_and(|it| it.kind != LineKind::Same),
            _ => false,
        };
        let mut near = vec![false; all.len()];
        for (at, _) in all.iter().enumerate().filter(|(_, row)| differs(row)) {
            let from = at.saturating_sub(DIFF_LINES_AROUND);
            let to = at
                .saturating_add(DIFF_LINES_AROUND)
                .min(all.len().saturating_sub(1));
            for near in near.get_mut(from..=to).unwrap_or_default() {
                *near = true;
            }
        }
        let mut pieces = Vec::new();
        let mut same = 0_usize;
        for (row, near) in all.into_iter().zip(near) {
            if near {
                if same > 0 {
                    pieces.push(Piece::Same(std::mem::take(&mut same)));
                }
                pieces.push(Piece::Row(row));
            } else {
                same = same.saturating_add(1);
            }
        }
        if same > 0 {
            pieces.push(Piece::Same(same));
        }
        self.pieces = pieces;
    }

    #[must_use]
    pub const fn state(&self) -> &DiffState {
        &self.state
    }

    pub const fn state_mut(&mut self) -> &mut DiffState {
        &mut self.state
    }

    #[must_use]
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    #[must_use]
    pub fn lines(&self) -> &[Line] {
        self.state.lines().unwrap_or_default()
    }

    /// The first and the last piece of the current difference.
    #[must_use]
    pub fn current(&self) -> Option<(usize, usize)> {
        let rows: Vec<Row> = self
            .pieces
            .iter()
            .map(|piece| match piece {
                Piece::Row(row) => *row,
                Piece::Same(_) => Row::Pair(None, None),
            })
            .collect();
        current_rows(&self.state, &rows)
    }

    /// What is shown of the line at `at`: of a long one the part around the first place where it
    /// differs from the line on the other side.
    #[must_use]
    pub fn shown(&self, at: usize) -> Option<Shown> {
        let line = self.lines().get(at)?;
        let start = self.starts.iter().find(|(of, _)| *of == at);
        let start = start.map_or(0, |(_, start)| *start);
        let text: String = line
            .text
            .chars()
            .skip(start)
            .take(DIFF_LINE_SHOWN)
            .collect();
        let shown = text.chars().count();
        let count = line.text.chars().count();
        Some(Shown {
            left: [start, count.saturating_sub(start).saturating_sub(shown)],
            text,
        })
    }

    /// The kind and the number of the line at `at`, as assistive technology is told it.
    #[must_use]
    pub fn said(&self, at: usize) -> Option<String> {
        let line = self.lines().get(at)?;
        let place = line.after.or(line.before).unwrap_or(0);
        let place = tr!("line {number}", number = number(place));
        Some(match line.kind {
            LineKind::Same => tr!("The same: {path}", path = place),
            LineKind::Added => change_label(ChangeKind::Added, &place),
            LineKind::Removed => change_label(ChangeKind::Removed, &place),
        })
    }
}

/// Where what is shown of the long lines begins: a bit before the first place where a line differs
/// from the one it stands beside.
fn starts(lines: &[Line]) -> Vec<(usize, usize)> {
    let long = |line: &Line| line.text.chars().nth(DIFF_LINE_SHOWN).is_some();
    let mut starts = Vec::new();
    for row in super::diff_state::pairs(lines) {
        let Row::Pair(Some(left), Some(right)) = row else {
            continue;
        };
        let (Some(one), Some(other)) = (lines.get(left), lines.get(right)) else {
            continue;
        };
        if left == right || !(long(one) || long(other)) {
            continue;
        }
        let (one, other) = (one.text.chars(), other.text.chars());
        let same = one.zip(other).take_while(|(a, b)| a == b).count();
        let from = same.saturating_sub(DIFF_LINE_BEFORE);
        starts.extend([(left, from), (right, from)]);
    }
    starts
}

#[cfg(test)]
mod tests {
    use firecraft_model::firestore::{DatabaseName, Map, Value};
    use firecraft_testkit::covers;

    use super::{ByLine, Piece};
    use crate::data_views::diff::LineKind;
    use crate::data_views::diff_state::{DiffLayout, Row};
    use crate::tokens::data::{DIFF_LINE_BEFORE, DIFF_LINES_AROUND};

    fn this() -> DatabaseName {
        DatabaseName::new("demo-project", "(default)").expect("a database")
    }

    fn numbers(count: i64, changed: i64, to: i64) -> Map {
        let of = |at: i64| Value::Integer(if at == changed { to } else { at });
        (0..count).map(|at| (format!("f{at:03}"), of(at))).collect()
    }

    #[test]
    fn a_difference_stands_among_the_lines_around_it_in_either_layout() {
        covers!("UX-114");
        let (before, after) = (numbers(100, 50, 50), numbers(100, 50, 7_000));
        let mut compared = ByLine::of(Some(&before), Some(&after), &this());
        assert_eq!(compared.state().count(), 1);
        let around = DIFF_LINES_AROUND;
        // Before it, the brace and fifty fields; after it, forty-nine and the brace.
        assert_eq!(compared.pieces().first(), Some(&Piece::Same(51 - around)));
        assert_eq!(compared.pieces().last(), Some(&Piece::Same(50 - around)));
        assert_eq!(
            compared.pieces().len(),
            around.saturating_mul(2).saturating_add(4)
        );
        assert_eq!(compared.current(), Some((around + 1, around + 2)));
        let kinds: Vec<_> = compared.lines().iter().map(|line| line.kind).collect();
        assert_eq!(kinds[51..53], [LineKind::Removed, LineKind::Added]);

        compared.set_layout(DiffLayout::SideBySide);
        assert_eq!(
            compared.pieces().len(),
            around.saturating_mul(2).saturating_add(3)
        );
        assert_eq!(
            compared.pieces()[around + 1],
            Piece::Row(Row::Pair(Some(51), Some(52)))
        );
        assert_eq!(compared.said(51).as_deref(), Some("Removed: line 52"));
    }

    #[test]
    fn a_long_line_is_shown_where_it_differs_and_one_that_is_not_there_has_no_line() {
        covers!("UX-114");
        let text = |end: &str| -> Map {
            let long = format!("{}{end}", "x".repeat(50_000));
            [(String::from("a"), Value::String(long))]
                .into_iter()
                .collect()
        };
        let (before, after) = (text("before"), text("after"));
        let compared = ByLine::of(Some(&before), Some(&after), &this());
        for (at, end) in [(1, "before"), (2, "after")] {
            let shown = compared.shown(at).expect("the line is there");
            assert!(shown.text.contains(end), "{}", shown.text);
            assert!(shown.left[0] > 49_000 && shown.left[1] == 0);
            assert!(shown.text.chars().count() <= DIFF_LINE_BEFORE + 10);
        }
        let created = ByLine::of(None, Some(&after), &this());
        assert_eq!(created.lines().len(), 3);
        assert!(created.lines().iter().all(|it| it.kind == LineKind::Added));
    }
}
