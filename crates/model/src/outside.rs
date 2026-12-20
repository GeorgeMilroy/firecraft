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

/// What a character that must not be shown as it is becomes: U+FFFD, the replacement character,
/// which every font that FireCraft ships draws as a visible mark.
pub const MARK: char = '\u{FFFD}';

/// What follows a value that was cut: U+2026, the horizontal ellipsis.
pub const ELLIPSIS: char = '\u{2026}';

/// A value from outside FireCraft, cleaned for showing (SEC-128).
///
/// It holds no secret: it is what a user may see. Its `Debug` form shows the cleaned value.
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

impl fmt::Debug for OutsideText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("OutsideText").field(&self.full).finish()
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
