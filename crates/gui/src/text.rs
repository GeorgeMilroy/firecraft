//! The embedded fonts (UX-065, SEC-071), the type scale, and text made safe to draw.
//!
//! - **Space Grotesk** Bold for titles, **DM Mono** for data and code, **Lucide** for icons.
//! - **Inter** for interface text, as one static file for each of Regular, `SemiBold` and Bold.
//!   The toolkit's text system on Linux and the web takes a face's weight from the file and does
//!   not set the weight axis of a variable font, so a variable Inter would draw every weight as
//!   Regular.
//!
//! The files are in `assets/fonts/` beside their licenses and are compiled in; nothing is loaded
//! from the network or the disk.

use std::borrow::Cow;

use firecraft_model::literal::must_escape;
use firecraft_model::outside::{ELLIPSIS, MARK};
use firecraft_ui_core::data_views::list::touch;
use gpui::{App, FontWeight, Pixels, SharedString, Styled, px};

use crate::theme::Theme;

/// The family of interface text.
pub const SANS: &str = "Inter";
/// The family of titles.
pub const TITLES: &str = "Space Grotesk";
/// The family of data, paths, IDs and code.
pub const MONO: &str = "DM Mono";
/// The family of icons.
pub const ICONS: &str = "lucide";

const FILES: [&[u8]; 6] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/SpaceGrotesk-Bold.ttf"),
    include_bytes!("../assets/fonts/DMMono-Regular.ttf"),
    include_bytes!("../assets/fonts/Lucide.ttf"),
];

/// Gives the toolkit the embedded fonts. Called once, when the app starts.
///
/// # Errors
/// The toolkit cannot read one of the files, which a test rules out for those embedded.
pub fn install(cx: &App) -> Result<(), String> {
    cx.text_system()
        .add_fonts(FILES.map(Cow::Borrowed).to_vec())
        .map_err(|error| error.to_string())
}

/// A step of the type scale (spec 006).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    /// The one large title of a screen.
    Display,
    /// Pages and dialogs.
    Title,
    Heading,
    Body,
    /// The label of a button, a selected tab, a column.
    Button,
    Small,
    Caption,
    /// The label over a section, which the caller writes in capitals ([`capitals`]).
    Label,
    Mono,
    MonoSmall,
    /// Values of data, in the face and the size that Settings gives them (UX-346).
    Data,
}

impl Type {
    /// The steps that have one face and one size.
    pub const ALL: [Self; 10] = [
        Self::Display,
        Self::Title,
        Self::Heading,
        Self::Body,
        Self::Button,
        Self::Small,
        Self::Caption,
        Self::Label,
        Self::Mono,
        Self::MonoSmall,
    ];

    #[must_use]
    pub const fn size(self, theme: &Theme) -> Pixels {
        let text = &theme.text;
        match self {
            Self::Display => text.display,
            Self::Title => text.title,
            Self::Heading => text.heading,
            Self::Body => text.body,
            Self::Button => text.button,
            Self::Small => text.small,
            Self::Caption => text.caption,
            Self::Label => text.label,
            Self::Mono => text.mono,
            Self::MonoSmall => text.mono_small,
            Self::Data => theme.data.size,
        }
    }

    #[must_use]
    pub const fn family(self, theme: &Theme) -> &'static str {
        match self {
            Self::Data => theme.data.family,
            Self::Display | Self::Title => TITLES,
            Self::Mono | Self::MonoSmall => MONO,
            Self::Heading
            | Self::Body
            | Self::Button
            | Self::Small
            | Self::Caption
            | Self::Label => SANS,
        }
    }

    #[must_use]
    pub const fn weight(self) -> FontWeight {
        match self {
            Self::Display | Self::Title | Self::Heading => FontWeight::BOLD,
            Self::Button | Self::Label => FontWeight::SEMIBOLD,
            Self::Body
            | Self::Small
            | Self::Caption
            | Self::Mono
            | Self::MonoSmall
            | Self::Data => FontWeight::NORMAL,
        }
    }
}

/// Sets an element's text in a step of the type scale.
pub trait Typeset: Styled + Sized {
    #[must_use]
    fn typeset(self, step: Type, theme: &Theme) -> Self {
        let size = step.size(theme);
        self.font_family(step.family(theme))
            .font_weight(step.weight())
            .text_size(size)
            .line_height(px((f32::from(size) * theme.line_height).round()))
    }
}

impl<T: Styled> Typeset for T {}

/// `text` as the label over a section is drawn. Assistive technology is given `text` itself.
#[must_use]
pub fn capitals(text: &str) -> String {
    text.to_uppercase()
}

/// The most characters of one text that are laid out: a longer one is cut with an ellipsis, so
/// that a hostile value cannot hold up a frame (UX-107). What it stands for stays whole.
pub const SHOWN_CHARACTERS: usize = 1_000;

/// `text` on one line, safe to draw: every control and format character, among them the
/// bidirectional controls and line breaks, is drawn as a mark (SEC-030, SEC-128), and a text of
/// more than [`SHOWN_CHARACTERS`] characters is cut.
#[must_use]
pub fn inert(text: &str) -> SharedString {
    clean(text, false)
}

/// As [`inert`], for a text of several lines: its line breaks stay.
#[must_use]
pub fn inert_lines(text: &str) -> SharedString {
    clean(text, true)
}

/// All of `text`, however long, in pieces that are drawn one below the other. Line breaks stay.
pub fn inert_pieces(text: &str) -> Vec<SharedString> {
    let mut pieces = Vec::new();
    let mut piece = String::new();
    for (index, c) in text.chars().enumerate() {
        if index > 0 && index.is_multiple_of(SHOWN_CHARACTERS) {
            pieces.push(clean(&std::mem::take(&mut piece), true));
        }
        piece.push(c);
    }
    pieces.push(clean(&piece, true));
    pieces
}

fn clean(text: &str, lines: bool) -> SharedString {
    let mut shown = String::with_capacity(text.len().min(SHOWN_CHARACTERS));
    for (index, c) in text.chars().enumerate() {
        if index == SHOWN_CHARACTERS {
            shown.push(ELLIPSIS);
            break;
        }
        shown.push(if must_escape(c) && !(lines && c == '\n') {
            MARK
        } else {
            c
        });
    }
    shown.into()
}

/// A name for assistive technology: the whole of `text`, with the characters that would
/// misrepresent it marked as they are drawn.
#[must_use]
pub fn spoken(text: &str) -> SharedString {
    text.chars()
        .map(|c| if must_escape(c) { MARK } else { c })
        .collect::<String>()
        .into()
}

/// As [`spoken`], for a text of several lines, whose line breaks are no marks. It can be long, so
/// that a debug build counts what is read of it.
#[must_use]
pub fn spoken_lines(text: &str) -> SharedString {
    touch(text.len());
    let is_plain = |byte: u8| byte == b'\n' || byte == b' ' || byte.is_ascii_graphic();
    if text.bytes().all(is_plain) {
        return text.to_owned().into();
    }
    let mut told = String::with_capacity(text.len());
    let mark = |c: char| {
        if must_escape(c) && c != '\n' { MARK } else { c }
    };
    told.extend(text.chars().map(mark));
    told.into()
}

#[cfg(test)]
mod tests {
    use super::{SHOWN_CHARACTERS, inert, inert_lines, inert_pieces, spoken};
    use firecraft_model::literal::must_escape;
    use firecraft_testkit::covers;
    use firecraft_testkit::property::proptest::prelude::*;
    use firecraft_testkit::property::{config, hostile_text};

    #[test]
    fn hostile_text_is_marked_and_cut_and_its_name_stays_whole() {
        covers!("SEC-128");
        assert_eq!(inert("a\u{202e}b\nc\u{0}").as_ref(), "a□b□c□");
        assert_eq!(inert_lines("a\nb\u{200b}").as_ref(), "a\nb□");
        let long = "x".repeat(SHOWN_CHARACTERS * 3);
        let shown = inert(&long);
        assert_eq!(shown.chars().count(), SHOWN_CHARACTERS + 1);
        assert!(shown.ends_with('…'));
        assert_eq!(spoken(&long).len(), long.len());
        let exact = "x".repeat(SHOWN_CHARACTERS);
        assert_eq!(inert(&exact).as_ref(), exact);
    }

    #[test]
    fn a_long_text_can_be_drawn_whole() {
        covers!("SEC-128");
        let long = format!("{}\u{202e}end", "x".repeat(SHOWN_CHARACTERS * 2));
        let pieces = inert_pieces(&long);
        assert_eq!(pieces.len(), 3);
        assert_eq!(pieces.concat(), long.replace('\u{202e}', "□"));
        assert_eq!(inert_pieces("").len(), 1);
    }

    proptest! {
        #![proptest_config(config(256))]

        /// Whatever the text is, what is drawn and what is said of it has no character that would
        /// misrepresent it, and what is drawn is no longer than one frame can lay out.
        #[test]
        fn any_text_is_drawn_and_said_inert(text in hostile_text(3_000)) {
            covers!("SEC-128");
            covers!(P: "ARC-004");
            let shown = inert(&text);
            prop_assert!(!shown.contains(must_escape));
            prop_assert!(shown.chars().count() <= SHOWN_CHARACTERS + 1);
            let said = spoken(&text);
            prop_assert!(!said.contains(must_escape));
            prop_assert_eq!(said.chars().count(), text.chars().count());
            let bad = |c: char| c != '\n' && must_escape(c);
            prop_assert!(!inert_lines(&text).contains(bad));
            let pieces = inert_pieces(&text);
            prop_assert!(pieces.iter().all(|it| it.chars().count() <= SHOWN_CHARACTERS));
            let whole = pieces.concat();
            prop_assert!(!whole.contains(bad));
            prop_assert_eq!(whole.chars().count(), text.chars().count());
        }
    }
}
