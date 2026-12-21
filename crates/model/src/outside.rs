//! Names, addresses and codes that come from outside FireCraft, made safe to show (SEC-128).
//!
//! A project's display name and ID as Google lists them, an account's e-mail address and an
//! error code from an answer or from a sign-in's redirect are written by someone else. Shown as
//! they are, a control character could break a line, a bidirectional control could make
//! `moc.elpmaxe@a` read as an address it is not, and a very long value could push the rest of a
//! message off the screen. [`OutsideText::clean`] replaces every character [`must_escape`] names
//! (the controls, the format characters of category Cf and the line and paragraph separators,
//! the classification SEC-126 uses for a program's location as well) with a visible mark, and
//! cuts what is shown at [`SHOWN_CHARACTERS`] characters with an ellipsis. The whole cleaned value
//! stays available for the details.
//!
//! This is not for data read from a project, which SEC-030 governs and which is never cut or
//! altered.

use std::fmt;

use crate::literal::must_escape;

/// The most characters shown before the ellipsis (SEC-128).
pub const SHOWN_CHARACTERS: usize = 200;

/// What a character that must not be shown as it is becomes: U+25A1, the white square. The
/// replacement character U+FFFD would say the same, but the fonts that FireCraft embeds have no
/// glyph for it; they all draw this one, and a test of the interface holds them to it.
pub const MARK: char = '\u{25A1}';

/// What follows a value that was cut: U+2026, the horizontal ellipsis.
pub const ELLIPSIS: char = '\u{2026}';

/// A value from outside FireCraft, cleaned for showing (SEC-128).
///
/// It holds no secret, but it may name an account or a project, which a log must not (SEC-041):
/// its `Debug` form shows its length only, and [`OutsideText::shown`] and
/// [`OutsideText::details`] are the only ways to the text.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct OutsideText {
    shown: String,
    full: String,
    cut: bool,
}

impl OutsideText {
    /// Cleans `raw`: every character [`must_escape`] names becomes [`MARK`], and what is shown
    /// stops after [`SHOWN_CHARACTERS`] characters with [`ELLIPSIS`].
    #[must_use]
    pub fn clean(raw: &str) -> Self {
        let full: String = raw
            .chars()
            .map(|c| if must_escape(c) { MARK } else { c })
            .collect();
        let cut = full.chars().nth(SHOWN_CHARACTERS).is_some();
        let shown = if cut {
            let mut shown: String = full.chars().take(SHOWN_CHARACTERS).collect();
            shown.push(ELLIPSIS);
            shown
        } else {
            full.clone()
        };
        Self { shown, full, cut }
    }

    /// What is shown in a list, a heading or a message: cleaned and cut.
    #[must_use]
    pub fn shown(&self) -> &str {
        &self.shown
    }

    /// The whole cleaned value, for the details.
    #[must_use]
    pub fn details(&self) -> &str {
        &self.full
    }

    /// Whether [`OutsideText::shown`] was cut.
    #[must_use]
    pub const fn was_cut(&self) -> bool {
        self.cut
    }
}

/// Shows the length only, counted in characters of the whole cleaned value. Cleaning replaces
/// each character by exactly one mark, so this is also the length of what was received.
impl fmt::Debug for OutsideText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OutsideText(<{} characters>)", self.full.chars().count())
    }
}

#[cfg(test)]
mod tests {
    use super::{ELLIPSIS, MARK, OutsideText, SHOWN_CHARACTERS};
    use firecraft_testkit::covers;

    #[test]
    fn every_disguising_character_becomes_a_visible_mark() {
        covers!("SEC-128");
        for disguise in [
            '\u{0}',
            '\n',
            '\r',
            '\t',
            '\u{1b}',
            '\u{7f}',
            '\u{85}',
            '\u{202E}',
            '\u{2066}',
            '\u{200B}',
            '\u{200F}',
            '\u{FEFF}',
            '\u{2028}',
            '\u{2029}',
            '\u{E0041}',
        ] {
            let raw = format!("a{disguise}b");
            let text = OutsideText::clean(&raw);
            assert_eq!(
                text.shown(),
                format!("a{MARK}b"),
                "{:x}",
                u32::from(disguise)
            );
            assert_eq!(text.details(), text.shown());
        }
        // Text a user may legitimately see is kept, other scripts included.
        let plain = OutsideText::clean("Démo – プロジェクト user@example.com");
        assert_eq!(plain.shown(), "Démo – プロジェクト user@example.com");
        assert!(!plain.was_cut());
    }

    #[test]
    fn debug_shows_no_character_of_the_value_only_its_length() {
        covers!("SEC-041", "SEC-128");
        let raw = "held.person@example.com\u{202E}";
        let text = OutsideText::clean(raw);
        let shown = format!("{text:?} {text:#?}");
        for part in [
            "held",
            "person",
            "@",
            "example",
            MARK.encode_utf8(&mut [0; 4]),
        ] {
            assert!(!shown.contains(part), "{shown}");
        }
        // The length counts characters: each replaced character became exactly one mark.
        assert_eq!(format!("{text:?}"), "OutsideText(<24 characters>)");
        assert_eq!(text.details().chars().count(), raw.chars().count());
        // The text is reached only through the two accessors.
        assert_eq!(text.shown(), format!("held.person@example.com{MARK}"));
    }

    #[test]
    fn a_long_value_is_cut_at_two_hundred_characters_and_kept_whole_for_the_details() {
        covers!("SEC-128");
        let exactly = "é".repeat(SHOWN_CHARACTERS);
        let text = OutsideText::clean(&exactly);
        assert_eq!(text.shown(), exactly);
        assert!(!text.was_cut());

        let longer = format!("{exactly}x\u{202E}");
        let text = OutsideText::clean(&longer);
        assert!(text.was_cut());
        assert_eq!(text.shown(), format!("{exactly}{ELLIPSIS}"));
        assert_eq!(text.details(), format!("{exactly}x{MARK}"));
    }
}
