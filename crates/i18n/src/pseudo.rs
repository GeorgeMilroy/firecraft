//! The pseudo-language `en-XA` (feature `pseudo`): English with its letters accented, wrapped in
//! brackets and padded to about 40% longer, made from the English text when it is looked up.
//!
//! A test or a screenshot then shows at once which text went through `tr!` (accented, bracketed)
//! and which did not, and whether layout survives longer text (ARC-073). Because the text is
//! generated rather than kept in a catalog, the pseudo-language is complete for every message
//! the moment the message is written, and needs no upkeep. Placeholders, `{{` and `}}` and the
//! choice of plural form (by the English rules) are left as they are, so the generated text is
//! filled exactly as the English text would be.

use core::fmt::Write as _;

use crate::catalog::Catalog;
use crate::placeholder::{Piece, next_piece};

/// The catalog the pseudo-language's `Language` points to. It has no entries: the lookup sees
/// `pseudo` and generates the text instead.
pub(crate) static CATALOG: Catalog = Catalog {
    tag: "en-XA",
    name: "Ëñĝļîšĥ (pšéüðö)",
    complete: true,
    reviewed: false,
    pseudo: true,
    default_for_language: false,
    entries: &[],
};

/// The pseudo-language pattern for an English pattern: its letters accented, its placeholders
/// and brace escapes kept, in brackets and followed by padding, so that the whole is at least 40%
/// longer than the English text.
pub(crate) fn pattern(english: &str) -> String {
    let length = english.chars().count();
    // The brackets and the space before the padding count towards the 40%, with at least one
    // padding dot so that the end of the text is visible.
    let padding = length
        .saturating_mul(2)
        .div_ceil(5)
        .saturating_sub(3)
        .max(1);
    let mut out = String::with_capacity(english.len().saturating_mul(2));
    out.push('[');
    let mut rest = english.as_bytes();
    while let Some((piece, tail)) = next_piece(rest) {
        match piece {
            // Pieces end only before an ASCII brace, so every run is whole UTF-8.
            Piece::Text(run) => out.extend(
                core::str::from_utf8(run)
                    .unwrap_or_default()
                    .chars()
                    .map(accented),
            ),
            Piece::Brace(brace) => {
                out.push(char::from(brace));
                out.push(char::from(brace));
            }
            Piece::Placeholder(name) => {
                let _ = write!(
                    out,
                    "{{{}}}",
                    core::str::from_utf8(name).unwrap_or_default()
                );
            }
            Piece::Stray(brace) => out.push(char::from(brace)),
        }
        rest = tail;
    }
    out.push(' ');
    out.extend(core::iter::repeat_n('·', padding));
    out.push(']');
    out
}

/// An accented form of an ASCII letter that still reads as the letter. Only Latin-1 and Latin
/// Extended-A letters are used, which every embedded font covers; letters without such a form
/// stay as they are.
const fn accented(letter: char) -> char {
    match letter {
        'a' => 'á',
        'c' => 'ç',
        'd' => 'ð',
        'e' => 'é',
        'g' => 'ĝ',
        'h' => 'ĥ',
        'i' => 'î',
        'j' => 'ĵ',
        'k' => 'ķ',
        'l' => 'ļ',
        'n' => 'ñ',
        'o' => 'ö',
        'p' => 'þ',
        'r' => 'ŕ',
        's' => 'š',
        't' => 'ţ',
        'u' => 'ü',
        'w' => 'ŵ',
        'y' => 'ý',
        'z' => 'ž',
        'A' => 'Å',
        'C' => 'Ç',
        'D' => 'Ð',
        'E' => 'É',
        'G' => 'Ĝ',
        'H' => 'Ĥ',
        'I' => 'Î',
        'J' => 'Ĵ',
        'K' => 'Ķ',
        'L' => 'Ļ',
        'N' => 'Ñ',
        'O' => 'Ö',
        'P' => 'Þ',
        'R' => 'Ŕ',
        'S' => 'Š',
        'T' => 'Ţ',
        'U' => 'Ü',
        'W' => 'Ŵ',
        'Y' => 'Ý',
        'Z' => 'Ž',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::pattern;
    use firecraft_testkit::covers;

    #[test]
    fn letters_are_accented_and_everything_else_kept() {
        covers!("ARC-071");
        assert_eq!(pattern("Open"), "[Öþéñ ·]");
        assert_eq!(
            pattern("Connected to {project}"),
            "[Çöññéçţéð ţö {project} ······]"
        );
        assert_eq!(
            pattern("Fields look like {{name}}"),
            "[Fîéļðš ļööķ ļîķé {{ñámé}} ·······]"
        );
        assert_eq!(pattern("1,000 × ✓"), "[1,000 × ✓ ·]");
        assert_eq!(pattern(""), "[ ·]");
    }

    #[test]
    fn the_text_is_at_least_forty_percent_longer() {
        covers!("ARC-071");
        for english in [
            "",
            "Open",
            "Settings",
            "Connected to {project}",
            "Moved {count} documents to {folder}",
            &"a".repeat(1000),
        ] {
            let english_length = english.chars().count();
            let pseudo_length = pattern(english).chars().count();
            assert!(
                pseudo_length.saturating_mul(5) >= english_length.saturating_mul(7),
                "{english:?}: {pseudo_length} characters"
            );
        }
    }
}
