//! Where the lines of a text begin and in which row each is drawn, kept in step with the text
//! while it is typed, so that a caret that moves costs the same in a long text as in a short one.

use std::cell::{OnceCell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use firecraft_model::outside::ELLIPSIS;
use firecraft_ui_core::data_views::json::Hint;
use firecraft_ui_core::data_views::list::touch;
use gpui::SharedString;

use super::rows::{Widths, columns_of, count, parts};

/// For how many widths the rows are kept: the layout asks for more than one in a frame.
const WIDTHS: usize = 2;
/// The most characters that stand behind a line: a line may hold thousands of values.
const SAID: usize = 1_000;

/// The rows of the lines at one width.
struct Rows {
    columns: usize,
    /// The first row of each line, and behind them how many there are.
    first: Rc<Vec<usize>>,
}

/// See the module documentation. It is worked out when it is first asked for.
#[derive(Default)]
pub(super) struct Places {
    /// Where each line begins.
    starts: OnceCell<Vec<usize>>,
    /// How long the longest line is.
    longest: OnceCell<usize>,
    rows: RefCell<Vec<Rows>>,
    /// How wide the characters are.
    pub widths: Widths,
}

fn starts_of(text: &str) -> Vec<usize> {
    let breaks = text.match_indices('\n').map(|(at, _)| at.saturating_add(1));
    std::iter::once(0).chain(breaks).collect()
}

/// Moves each of `places` from `from` on, which counted from `was`, to count from `is`.
fn shift(places: &mut [usize], from: usize, was: usize, is: usize) {
    for place in places.iter_mut().skip(from) {
        *place = place.saturating_sub(was).saturating_add(is);
    }
}

/// Those of `hints` that are of the line `line`.
pub(super) fn hints_of(hints: &[Hint], line: usize) -> &[Hint] {
    let from = hints.partition_point(|hint| hint.line < line);
    let to = hints.partition_point(|hint| hint.line <= line);
    hints.get(from..to).unwrap_or_default()
}

/// What stands behind the line that has `hints`, as far as anybody reads it there.
pub(super) fn said(hints: &[Hint]) -> Option<String> {
    let (first, others) = hints.split_first()?;
    let mut said = first.said.clone();
    for hint in others {
        if said.len() > SAID.saturating_mul(4) {
            break;
        }
        said.push_str(", ");
        said.push_str(&hint.said);
    }
    if let Some((end, _)) = said.char_indices().nth(SAID) {
        said.truncate(end);
        said.push(ELLIPSIS);
    }
    Some(said)
}

/// Whether what stands behind a line, whose last row is `last`, has a row of its own below it.
pub(super) fn is_below(
    last: &str,
    hint: Option<&str>,
    columns: Option<usize>,
    widths: &Widths,
) -> bool {
    /// What is between the two.
    const BETWEEN: usize = 2;
    let Some((hint, columns)) = hint.zip(columns) else {
        return false;
    };
    let of = |text: &str| columns_of(text, |c| widths.of(c));
    of(last).saturating_add(BETWEEN).saturating_add(of(hint)) > columns
}

/// How many rows `line` takes with the `hints` of it.
fn rows_of(line: &str, hints: &[Hint], columns: usize, widths: &Widths) -> usize {
    let Some(hint) = said(hints) else {
        return count(line, Some(columns), |c| widths.of(c));
    };
    let parts = parts(line, Some(columns), |c| c, |c| widths.of(c));
    let last = parts.last().and_then(|last| line.get(last.from..last.to));
    let below = is_below(last.unwrap_or_default(), Some(&hint), Some(columns), widths);
    parts.len().saturating_add(usize::from(below))
}

impl Places {
    fn starts(&self, text: &str) -> &[usize] {
        self.starts.get_or_init(|| starts_of(text))
    }

    /// How many lines there are.
    pub fn lines(&self, text: &str) -> usize {
        self.starts(text).len()
    }

    /// How many bytes the longest line has.
    pub fn longest(&self, text: &str) -> usize {
        *self.longest.get_or_init(|| {
            let starts = self.starts(text);
            let ends = starts.iter().skip(1).copied();
            let ends = ends.chain([text.len().saturating_add(1)]);
            let lengths = starts
                .iter()
                .zip(ends)
                .map(|(start, end)| end.saturating_sub(*start));
            lengths.max().unwrap_or_default().saturating_sub(1)
        })
    }

    /// The number of the line that the place `at` is in.
    pub fn line_at(&self, text: &str, at: usize) -> usize {
        let after = self.starts(text).partition_point(|start| *start <= at);
        after.saturating_sub(1)
    }

    /// Where the line `line` is, without what ends it.
    pub fn line(&self, text: &str, line: usize) -> Range<usize> {
        let starts = self.starts(text);
        let start = starts.get(line).copied().unwrap_or(text.len());
        let next = starts.get(line.saturating_add(1));
        start..next.map_or(text.len(), |next| next.saturating_sub(1))
    }

    fn rows(&self, text: &str, hints: &[Hint], columns: usize) -> Rc<Vec<usize>> {
        let mut held = self.rows.borrow_mut();
        if let Some(rows) = held.iter().find(|rows| rows.columns == columns) {
            return Rc::clone(&rows.first);
        }
        let lines = self.lines(text);
        let mut first = Vec::with_capacity(lines.saturating_add(1));
        let (mut row, mut hints) = (0_usize, hints);
        first.push(row);
        for (at, line) in text.split('\n').enumerate() {
            let here = hints.iter().take_while(|hint| hint.line <= at).count();
            let (of_line, others) = hints.split_at_checked(here).unwrap_or_default();
            hints = others;
            row = row.saturating_add(rows_of(line, of_line, columns, &self.widths));
            first.push(row);
        }
        let first = Rc::new(first);
        if held.len() >= WIDTHS {
            held.remove(0);
        }
        held.push(Rows {
            columns,
            first: Rc::clone(&first),
        });
        first
    }

    /// How many rows there are.
    pub fn count(&self, text: &str, hints: &[Hint], columns: Option<usize>) -> usize {
        columns.map_or_else(
            || self.lines(text),
            |columns| {
                let rows = self.rows(text, hints, columns);
                rows.last().copied().unwrap_or_default()
            },
        )
    }

    /// The first row of the line `line`.
    pub fn row_of(&self, text: &str, hints: &[Hint], columns: Option<usize>, line: usize) -> usize {
        columns.map_or(line, |columns| {
            let rows = self.rows(text, hints, columns);
            rows.get(line).copied().unwrap_or_default()
        })
    }

    /// The line that the row `row` is of, or the last.
    pub fn line_of_row(
        &self,
        text: &str,
        hints: &[Hint],
        columns: Option<usize>,
        row: usize,
    ) -> usize {
        let last = self.lines(text).saturating_sub(1);
        let line = columns.map_or(row, |columns| {
            let rows = self.rows(text, hints, columns);
            rows.partition_point(|first| *first <= row)
                .saturating_sub(1)
        });
        line.min(last)
    }

    /// The text is another one.
    pub fn forget(&mut self) {
        *self = Self {
            widths: std::mem::take(&mut self.widths),
            ..Self::default()
        };
    }

    /// What stands behind the lines is another.
    pub fn forget_rows(&mut self) {
        self.rows.get_mut().clear();
    }

    /// In the place of `range` in the text, `new` bytes stand now, which makes it `text`. The
    /// `hints` of the lines that were changed go, and the others move with their lines.
    pub fn splice(&mut self, text: &str, range: &Range<usize>, new: usize, hints: &mut Vec<Hint>) {
        self.longest.take();
        let Some(starts) = self.starts.get_mut() else {
            return;
        };
        let line_at = |at: usize| {
            let after = starts.partition_point(|start| *start <= at);
            after.saturating_sub(1)
        };
        let (first, last) = (line_at(range.start), line_at(range.end));
        let put = range.start..range.start.saturating_add(new);
        let breaks = text.get(put.clone()).unwrap_or_default();
        let breaks = breaks.match_indices('\n');
        let breaks = breaks.map(|(at, _)| put.start.saturating_add(at).saturating_add(1));
        let breaks: Vec<usize> = breaks.collect();
        let added = breaks.len();
        starts.splice(first.saturating_add(1)..last.saturating_add(1), breaks);
        let others = first.saturating_add(added).saturating_add(1);
        shift(starts, others, range.end, put.end);

        let gone = hints.partition_point(|hint| hint.line < first)
            ..hints.partition_point(|hint| hint.line <= last);
        let behind = gone.start;
        hints.drain(gone);
        for hint in hints.iter_mut().skip(behind) {
            hint.line = hint.line.saturating_sub(last).saturating_add(first);
            hint.line = hint.line.saturating_add(added);
        }

        let changed = text.get(starts.get(first).copied().unwrap_or_default()..);
        for rows in self.rows.get_mut() {
            let held = Rc::make_mut(&mut rows.first);
            let was = held.get(last.saturating_add(1)).copied();
            let mut row = held.get(first).copied().unwrap_or_default();
            let lines = changed.unwrap_or_default().split('\n');
            let mut firsts = Vec::with_capacity(added.saturating_add(1));
            for line in lines.take(added.saturating_add(1)) {
                row = row.saturating_add(rows_of(line, &[], rows.columns, &self.widths));
                firsts.push(row);
            }
            held.splice(first.saturating_add(1)..last.saturating_add(2), firsts);
            shift(held, others.saturating_add(1), was.unwrap_or(row), row);
        }
    }
}

/// The text as it is told to assistive technology, which is worked out once for each text.
#[derive(Default)]
pub(super) struct Told(OnceCell<SharedString>);

impl Told {
    pub fn of(&self, text: &str) -> SharedString {
        let told = || {
            touch(text.len());
            crate::text::spoken_lines(text)
        };
        self.0.get_or_init(told).clone()
    }

    pub fn forget(&mut self) {
        self.0.take();
    }
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::{Hint, Places};

    fn hint(line: usize, said: &str) -> Hint {
        Hint {
            line,
            end: 0,
            said: said.to_owned(),
        }
    }

    /// The places that were kept in step are those of the text as it is.
    #[test]
    fn the_places_stay_in_step_with_what_is_typed() {
        covers!(UI: "UX-216");
        let begun = "{\n  \"a\": \"abcdefghij\",\n\n  \"漢字漢字漢字\": 1\n}";
        for (from, to, new) in [
            (0, 0, "x"),
            (0, 0, "\n"),
            (0, begun.len(), ""),
            (0, begun.len(), "a\nb"),
            (1, 2, ""),
            (4, 9, "one\ntwo\r\n\nthree of them, and longer"),
            (begun.len(), begun.len(), "\n"),
            (
                begun.len().saturating_sub(1),
                begun.len(),
                "a line that is longer\n",
            ),
            (24, 26, ""),
        ] {
            for widths in [&[][..], &[7], &[7, 12]] {
                let mut text = begun.to_owned();
                let mut hints = vec![hint(1, "the hint of a line"), hint(4, "the last")];
                let mut places = Places::default();
                places.longest(&text);
                for width in widths {
                    places.count(&text, &hints, Some(*width));
                }
                text.replace_range(from..to, new);
                places.splice(&text, &(from..to), new.len(), &mut hints);
                let fresh = Places::default();
                let case = format!("{from} {to} {new:?} {widths:?}");
                assert_eq!(
                    places.starts.get(),
                    Some(&fresh.starts(&text).to_vec()),
                    "{case}"
                );
                for width in widths {
                    let kept = places.rows(&text, &hints, *width);
                    assert_eq!(kept, fresh.rows(&text, &hints, *width), "{case} {width}");
                    let columns = Some(*width);
                    for row in 0..fresh.count(&text, &hints, columns) {
                        let line = places.line_of_row(&text, &hints, columns, row);
                        assert!(places.row_of(&text, &hints, columns, line) <= row, "{case}");
                        let next = places.row_of(&text, &hints, columns, line.saturating_add(1));
                        assert!(row < next, "{case}");
                    }
                }
                let longest = text.split('\n').map(str::len).max();
                assert_eq!(Some(places.longest(&text)), longest, "{case}");
                for at in 0..=text.len() {
                    let line = places.line_at(&text, at);
                    assert!(line < places.lines(&text));
                    let place = places.line(&text, line);
                    assert!(place.start <= at && at <= place.end, "{case} {at}");
                }
            }
        }
    }

    #[test]
    fn what_stands_behind_a_line_ends_where_nobody_reads_on() {
        covers!(UI: "FS-220");
        let of = |count: usize| super::said(&vec![hint(0, "äb"); count]);
        assert_eq!(of(0), None);
        assert_eq!(of(2).as_deref(), Some("äb, äb"));
        for count in [252, 100_000] {
            let said = of(count).expect("there is something");
            assert_eq!(said.chars().count(), super::SAID.saturating_add(1));
            assert!(said.ends_with('…'));
        }
    }

    #[test]
    fn a_hint_goes_with_its_line_until_that_is_changed() {
        covers!(UI: "FS-220");
        let of = |at: usize, new: &str| {
            let mut text = "one\ntwo\nthree\nfour".to_owned();
            let mut hints = vec![hint(0, "a"), hint(1, "b"), hint(1, "c"), hint(3, "d")];
            let mut places = Places::default();
            places.lines(&text);
            text.replace_range(at..at, new);
            places.splice(&text, &(at..at), new.len(), &mut hints);
            let left = hints.iter().map(|hint| (hint.line, hint.said.clone()));
            left.collect::<Vec<_>>()
        };
        let are = |wanted: &[(usize, &str)]| {
            let wanted = wanted
                .iter()
                .map(|(line, said)| (*line, (*said).to_owned()));
            wanted.collect::<Vec<_>>()
        };
        assert_eq!(of(5, "x"), are(&[(0, "a"), (3, "d")]));
        assert_eq!(
            of(9, "\n\n"),
            are(&[(0, "a"), (1, "b"), (1, "c"), (5, "d")])
        );
    }
}
