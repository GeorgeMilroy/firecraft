//! Where a line of a text goes on in the next row: after as many columns as there is room for.
//! The text itself is not touched. How many columns a character takes is measured in the font that
//! draws it, so that a row never holds more than fits, whatever script it is written in.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use firecraft_model::literal::must_escape;
use firecraft_model::outside::MARK;
use gpui::{Pixels, SharedString, TextRun, WindowTextSystem};
use unicode_segmentation::UnicodeSegmentation as _;

/// How many bytes of a letter are kept together: more than any that is written has, of which the
/// longest join a family of emoji. A document may hold one of a megabyte.
const LETTER: usize = 128;
/// The most bytes of a row, however little room they take: a letter may have marks without end.
const ROW: usize = 4_096;

/// A part of a line that is drawn in a row of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Part {
    /// Where it is in the line.
    pub from: usize,
    pub to: usize,
    /// Where it begins in the line as it is drawn.
    pub drawn: usize,
}

/// The font that a text is drawn in.
pub(super) struct Face {
    pub system: Rc<WindowTextSystem>,
    pub plain: TextRun,
    pub size: Pixels,
    /// How wide a digit is, which is what a column is.
    pub digit: f32,
}

/// How many columns each character takes. Each is measured once.
#[derive(Default)]
pub(super) struct Widths {
    face: Option<Face>,
    /// Those that were measured in it.
    known: RefCell<HashMap<char, usize>>,
}

impl Widths {
    /// Measures in `face` from now on. Whether that is another one than before.
    pub fn set(&mut self, face: Face) -> bool {
        let is_same = self.face.as_ref().is_some_and(|now| {
            now.plain.font == face.plain.font
                && now.size == face.size
                && now.digit.to_bits() == face.digit.to_bits()
        });
        if !is_same {
            *self = Self {
                face: Some(face),
                known: RefCell::default(),
            };
        }
        !is_same
    }

    /// Of `c`, as it is drawn. Letters that are drawn joined take no more than one by one.
    pub fn of(&self, c: char) -> usize {
        let c = if must_escape(c) { MARK } else { c };
        match u32::from(c) {
            // What ASCII draws.
            32..=126 => 1,
            // Accents, which stand over the letter before them.
            768..=879 => 0,
            // Kana, ideographs and Hangul syllables are as wide as they are high.
            12_353..=40_959 | 44_032..=55_203 => 2,
            _ => {
                let mut known = self.known.borrow_mut();
                *known.entry(c).or_insert_with(|| self.measured(c))
            }
        }
    }

    fn measured(&self, c: char) -> usize {
        let Some(face) = &self.face else {
            return 2;
        };
        let run = TextRun {
            len: c.len_utf8(),
            ..face.plain.clone()
        };
        let text = SharedString::from(c.to_string());
        let line = face.system.shape_line(text, face.size, &[run], None);
        // What is a hair wider than a digit is one of a font of the same width.
        let columns = (f32::from(line.width) / face.digit.max(1.0) - 0.01).ceil();
        super::code::whole(columns.max(0.0))
    }
}

/// Whether every character of `text` takes one column.
fn is_plain(text: &str) -> bool {
    text.bytes().all(|byte| matches!(byte, b' '..=b'~'))
}

/// The letters of `line` with their places, as `grapheme_indices` finds them, of which one that is
/// longer than [`LETTER`] is cut. Of two ASCII characters that follow each other the first is a
/// letter of its own, unless they end a line together, so that most of a text is not looked up in
/// the tables of Unicode.
fn letters(line: &str) -> impl Iterator<Item = (usize, &str)> {
    let bytes = line.as_bytes();
    let mut at = 0_usize;
    std::iter::from_fn(move || {
        let from = at;
        let first = bytes.get(from)?;
        let next = bytes.get(from.saturating_add(1));
        let is_alone = first.is_ascii() && *first != b'\r' && next.is_none_or(u8::is_ascii);
        at = if is_alone {
            from.saturating_add(1)
        } else {
            let most = line.floor_char_boundary(from.saturating_add(LETTER));
            let letter = line.get(from..most)?.graphemes(true).next()?;
            from.saturating_add(letter.len())
        };
        Some((from, line.get(from..at)?))
    })
}

pub(super) fn columns_of(text: &str, width: impl Fn(char) -> usize) -> usize {
    if is_plain(text) {
        return text.len();
    }
    text.chars().map(width).sum()
}

/// How many rows `line` takes; with no number of columns it takes one.
pub(super) fn count(line: &str, columns: Option<usize>, width: impl Fn(char) -> usize) -> usize {
    match columns {
        Some(columns) if is_plain(line) => line.len().div_ceil(columns.max(1)).max(1),
        Some(columns) => parts(line, Some(columns), |c| c, width).len(),
        None => 1,
    }
}

/// The rows of `line`, whose characters are drawn as `shown` says and take as many columns as
/// `width` says.
pub(super) fn parts(
    line: &str,
    columns: Option<usize>,
    shown: impl Fn(char) -> char,
    width: impl Fn(char) -> usize,
) -> Vec<Part> {
    let is_one = |columns: &usize| line.len() > *columns || !is_plain(line);
    let Some(columns) = columns.filter(is_one) else {
        return vec![Part {
            from: 0,
            to: line.len(),
            drawn: 0,
        }];
    };
    let mut rows = Rows {
        columns,
        filled: 0,
        drawn: 0,
        begun: Part {
            from: 0,
            to: 0,
            drawn: 0,
        },
        done: Vec::new(),
    };
    for (at, letter) in letters(line) {
        let taken: usize = letter.chars().map(&width).sum();
        let bytes: usize = letter.chars().map(|c| shown(c).len_utf8()).sum();
        if taken <= columns {
            rows.put(at, letter.len(), taken, bytes);
            continue;
        }
        // It is wider than a row: it goes on in the next one as well.
        for (within, c) in letter.char_indices() {
            let at = at.saturating_add(within);
            rows.put(at, c.len_utf8(), width(c), shown(c).len_utf8());
        }
    }
    rows.done.push(rows.begun);
    rows.done
}

/// Rows that are being filled.
struct Rows {
    columns: usize,
    /// How many columns of the last one are taken.
    filled: usize,
    /// How many bytes were drawn.
    drawn: usize,
    /// The last one, as far as it goes.
    begun: Part,
    done: Vec<Part>,
}

impl Rows {
    /// Puts what stands at `at` and has `bytes` bytes, and `drawn` where it is drawn, into the last
    /// row, or into another one where that is full.
    fn put(&mut self, at: usize, bytes: usize, columns: usize, drawn: usize) {
        let to = at.saturating_add(bytes);
        let is_full = self.filled.saturating_add(columns) > self.columns
            || to.saturating_sub(self.begun.from) > ROW;
        if at > self.begun.from && is_full {
            self.done.push(self.begun);
            self.begun = Part {
                from: at,
                to: at,
                drawn: self.drawn,
            };
            self.filled = 0;
        }
        self.begun.to = to;
        self.filled = self.filled.saturating_add(columns);
        self.drawn = self.drawn.saturating_add(drawn);
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use firecraft_testkit::covers;
    use gpui::{NoopTextSystem, TextRun, TextSystem, WindowTextSystem, black, font, px};
    use unicode_segmentation::UnicodeSegmentation as _;

    use super::{Face, LETTER, Part, ROW, Widths, count, letters, parts};

    /// Ideographs take two columns, a letter of Tamil three, and an accent none.
    fn width(c: char) -> usize {
        match c {
            '\u{300}'..='\u{36F}' => 0,
            '\u{B80}'..='\u{BFF}' => 3,
            '\u{900}'.. => 2,
            _ => 1,
        }
    }

    fn part_of<'a>(line: &'a str, part: &Part) -> &'a str {
        line.get(part.from..part.to)
            .expect("it is a part of the line")
    }

    /// No row takes more columns than there are, whatever is joined to one letter, but for a
    /// character that is wider than a row.
    #[test]
    fn a_row_holds_no_more_than_fits() {
        covers!(UI: "UX-216");
        for line in [
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}".repeat(9),
            "क्षत्रिय स्त्री ".repeat(9),
            "স্ত্রী ক্ষমতা ".repeat(9),
            "ที่นี่น้ำ".repeat(9),
            "கௌரவம் ஸ்ரீ ".repeat(9),
            "ae\u{301}\u{302}漢".repeat(9),
        ] {
            for columns in [1, 4, 7, 40] {
                let rows = parts(&line, Some(columns), |c| c, width);
                let texts: Vec<_> = rows.iter().map(|it| part_of(&line, it)).collect();
                assert_eq!(texts.concat(), line, "{columns}");
                for row in texts {
                    let taken: usize = row.chars().map(width).sum();
                    assert!(
                        taken <= columns || row.chars().count() == 1,
                        "{row} {columns}"
                    );
                }
                assert_eq!(
                    rows.len(),
                    count(&line, Some(columns), width),
                    "{line} {columns}"
                );
            }
        }
    }

    /// A character is measured again when it is drawn in another font.
    #[test]
    fn a_width_is_of_the_font_that_is_drawn() {
        covers!(UI: "UX-216");
        let system = Arc::new(TextSystem::new(Arc::new(NoopTextSystem)));
        let system = Rc::new(WindowTextSystem::new(system));
        let plain = TextRun {
            len: 1,
            font: font("Any"),
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = system.shape_line("0".into(), px(10.0), std::slice::from_ref(&plain), None);
        let digit = f32::from(line.width);
        let face = |size: f32| Face {
            system: Rc::clone(&system),
            plain: plain.clone(),
            size: px(size),
            digit,
        };
        let mut widths = Widths::default();
        for (size, wanted) in [(10.0, 1), (30.0, 3), (10.0, 1)] {
            assert!(widths.set(face(size)), "{size}");
            assert_eq!(widths.of('\u{e9}'), wanted, "{size}");
            assert!(!widths.set(face(size)), "{size}");
        }
    }

    /// A letter that never ends is cut between two characters, and no row is without end.
    #[test]
    fn a_letter_without_end_goes_on_in_the_next_row() {
        covers!(UI: "UX-216");
        let emoji = "\u{1f469}\u{200d}".repeat(20_000);
        let marks = format!("a{}", "\u{301}".repeat(20_000));
        for (line, longest) in [(&emoji, 40 * 4), (&marks, ROW)] {
            assert!(letters(line).all(|(_, letter)| letter.len() <= LETTER));
            let rows = parts(line, Some(40), |c| c, width);
            assert!(rows.len() > 9);
            assert!(
                rows.iter()
                    .all(|it| it.to > it.from && it.to.saturating_sub(it.from) <= longest)
            );
            let joined: String = rows.iter().map(|it| part_of(line, it)).collect();
            assert_eq!(&joined, line);
        }
    }

    #[test]
    fn the_letters_of_a_line_are_those_of_unicode() {
        covers!(UI: "UX-216");
        for line in [
            "",
            "a",
            "abc",
            "a\r\nb\r",
            "ae\u{301}b\u{301}",
            "\u{1f1e6}\u{1f1e7}\u{1f1e8}x",
            "1\u{fe0f}\u{20e3}2",
            "\u{1f468}\u{200d}\u{1f469}z\u{200d}y",
            "\u{600}a\t\u{1}",
        ] {
            let found: Vec<_> = letters(line).collect();
            let wanted: Vec<_> = line.grapheme_indices(true).collect();
            assert_eq!(found, wanted, "{line:?}");
        }
    }

    #[test]
    fn a_line_goes_on_in_the_next_row_without_losing_a_character() {
        covers!(UI: "UX-216");
        for line in ["", "abc", "abcdefghij", "äöü漢字漢字e\u{301}xyz", "漢漢漢"] {
            for columns in [1, 2, 3, 7, 100] {
                let rows = parts(line, Some(columns), |c| c, width);
                let joined: String = rows
                    .iter()
                    .filter_map(|it| line.get(it.from..it.to))
                    .collect();
                assert_eq!(joined, line, "{columns}");
                assert_eq!(
                    rows.len(),
                    count(line, Some(columns), width),
                    "{line} {columns}"
                );
            }
            assert_eq!(parts(line, None, |c| c, width).len(), 1);
        }
        // Where a character is drawn as another one, a row begins where that is drawn.
        let shown = |c| if c < ' ' { '\u{2423}' } else { c };
        let rows = parts("\u{1}\u{1}bc", Some(2), shown, width);
        let part = |from, to, drawn| Part { from, to, drawn };
        assert_eq!(rows, [part(0, 2, 0), part(2, 4, 6)]);
    }
}
