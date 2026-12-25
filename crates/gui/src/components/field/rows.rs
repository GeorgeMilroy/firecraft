//! Where a line of a text goes on in the next row: after as many columns as there is room for.
//! The text itself is not touched. A character that may be drawn wider than a digit counts as
//! two, so that a row never holds more than fits.

use unicode_segmentation::UnicodeSegmentation as _;

/// From where on characters may be drawn wide: the first of the Hangul Jamo.
const WIDE: u32 = 4_352;

/// A part of a line that is drawn in a row of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Part {
    /// Where it is in the line.
    pub from: usize,
    pub to: usize,
    /// Where it begins in the line as it is drawn.
    pub drawn: usize,
}

pub(super) fn columns_of(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    text.graphemes(true).map(wide).sum()
}

fn wide(letter: &str) -> usize {
    if letter.chars().any(|c| u32::from(c) >= WIDE) {
        2
    } else {
        1
    }
}

/// How many rows `line` takes; with no number of columns it takes one.
pub(super) fn count(line: &str, columns: Option<usize>) -> usize {
    match columns {
        Some(columns) if line.len() > columns => {
            if line.is_ascii() {
                line.len().div_ceil(columns.max(1))
            } else {
                parts(line, Some(columns), |c| c).len()
            }
        }
        _ => 1,
    }
}

/// The rows of `line`, whose characters are drawn as `shown` says.
pub(super) fn parts(line: &str, columns: Option<usize>, shown: impl Fn(char) -> char) -> Vec<Part> {
    let Some(columns) = columns.filter(|columns| line.len() > *columns) else {
        return vec![Part {
            from: 0,
            to: line.len(),
            drawn: 0,
        }];
    };
    let mut parts = Vec::new();
    let (mut from, mut drawn, mut taken, mut filled) = (0_usize, 0_usize, 0_usize, 0_usize);
    let mut begun = 0_usize;
    for (at, letter) in line.grapheme_indices(true) {
        let width = wide(letter);
        if filled > 0 && filled.saturating_add(width) > columns {
            parts.push(Part {
                from,
                to: at,
                drawn: begun,
            });
            (from, begun, filled) = (at, drawn, 0);
        }
        filled = filled.saturating_add(width);
        taken = at.saturating_add(letter.len());
        let bytes: usize = letter.chars().map(|c| shown(c).len_utf8()).sum();
        drawn = drawn.saturating_add(bytes);
    }
    parts.push(Part {
        from,
        to: taken,
        drawn: begun,
    });
    parts
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::{Part, count, parts};

    #[test]
    fn a_line_goes_on_in_the_next_row_without_losing_a_character() {
        covers!(UI: "UX-216");
        for line in ["", "abc", "abcdefghij", "äöü漢字漢字e\u{301}xyz", "漢漢漢"] {
            for columns in [1, 2, 3, 7, 100] {
                let rows = parts(line, Some(columns), |c| c);
                let joined: String = rows
                    .iter()
                    .filter_map(|it| line.get(it.from..it.to))
                    .collect();
                assert_eq!(joined, line, "{columns}");
                assert_eq!(rows.len(), count(line, Some(columns)), "{line} {columns}");
            }
            assert_eq!(parts(line, None, |c| c).len(), 1);
        }
        // Where a character is drawn as another one, a row begins where that is drawn.
        let rows = parts("\u{1}\u{1}bc", Some(2), |c| {
            if c < ' ' { '\u{2423}' } else { c }
        });
        let part = |from, to, drawn| Part { from, to, drawn };
        assert_eq!(rows, [part(0, 2, 0), part(2, 4, 6)]);
    }
}
