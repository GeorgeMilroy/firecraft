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
use std::ops::Range;

use firecraft_model::literal::{is_from_the_right, must_escape};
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

/// The left-to-right mark, which nothing draws. A line that begins with it is laid out from the
/// left, whatever letters follow.
const LEAD: char = '\u{200E}';

/// `text` on one line, safe to draw: every control and format character, among them the
/// bidirectional controls and line breaks, is drawn as a mark (SEC-030, SEC-128), and a text of
/// more than [`SHOWN_CHARACTERS`] characters is cut. A line with letters that are written from the
/// right is led ([`Led`]), so that this is for drawing alone: [`cleaned`] is for anything else.
#[must_use]
pub fn inert(text: &str) -> SharedString {
    led(&cleaned(text))
}

/// As [`inert`], for a text of several lines: its line breaks stay.
#[must_use]
pub fn inert_lines(text: &str) -> SharedString {
    led(&cleaned_lines(text))
}

/// All of `text`, however long, in pieces that are drawn one below the other. Line breaks stay.
pub fn inert_pieces(text: &str) -> Vec<SharedString> {
    let pieces = cleaned_pieces(text).into_iter();
    pieces.map(|piece| led(&piece)).collect()
}

/// What [`inert`] draws of `text`, without what leads its line: to compare, to search, to copy and
/// to say.
#[must_use]
pub fn cleaned(text: &str) -> SharedString {
    clean(text, false)
}

/// As [`cleaned`], for a text of several lines: its line breaks stay.
#[must_use]
pub fn cleaned_lines(text: &str) -> SharedString {
    clean(text, true)
}

/// `text`, which is clean already, as it is drawn: see [`Led`].
#[must_use]
pub fn led(text: &str) -> SharedString {
    Led::new(text).text
}

/// A clean text as it is drawn: each of its lines that has a letter written from the right begins
/// with a left-to-right mark.
///
/// Without it such a letter at the start of a line turns the whole line around, the application's
/// own words in it as well (UAX #9, rules P2 and P3). The text system of Linux and of the web then
/// gives the places of its letters from the right end of the line as if it were not wrapped, while
/// the toolkit wraps from the left: all but the end of the text was drawn outside its element,
/// where nobody sees it. The one of Windows lays out every line from the left already.
///
/// The mark is in nothing but what is drawn, and [`Led::at`] and [`Led::back`] go between the
/// places of the two texts.
pub(crate) struct Led {
    pub text: SharedString,
    /// Where in the clean text the lines begin that have a mark.
    leads: Vec<usize>,
}

impl Led {
    pub fn new(text: &str) -> Self {
        let mut leads = Vec::new();
        // Nothing else has a byte beyond ASCII, and most texts have none.
        if !text.is_ascii() {
            let mut from = 0_usize;
            for line in text.split_inclusive('\n') {
                if line.contains(is_from_the_right) {
                    leads.push(from);
                }
                from = from.saturating_add(line.len());
            }
        }
        if leads.is_empty() {
            return Self {
                text: text.to_owned().into(),
                leads,
            };
        }
        let marks = leads.len().saturating_mul(LEAD.len_utf8());
        let mut drawn = String::with_capacity(text.len().saturating_add(marks));
        let mut from = 0_usize;
        for lead in &leads {
            drawn.push_str(text.get(from..*lead).unwrap_or_default());
            drawn.push(LEAD);
            from = *lead;
        }
        drawn.push_str(text.get(from..).unwrap_or_default());
        Self {
            text: drawn.into(),
            leads,
        }
    }

    /// Where the byte `at` of the clean text is drawn: after the mark that leads its line.
    pub fn at(&self, at: usize) -> usize {
        let marks = self.leads.partition_point(|lead| *lead <= at);
        at.saturating_add(marks.saturating_mul(LEAD.len_utf8()))
    }

    /// The byte of the clean text that is drawn at `drawn`.
    pub fn back(&self, drawn: usize) -> usize {
        let mark = LEAD.len_utf8();
        let mut taken = 0_usize;
        for lead in &self.leads {
            let begins = lead.saturating_add(taken);
            if drawn <= begins {
                break;
            }
            taken = taken.saturating_add(mark.min(drawn.saturating_sub(begins)));
        }
        drawn.saturating_sub(taken)
    }

    /// Where a range of the clean text is drawn.
    pub fn range(&self, of: &Range<usize>) -> Range<usize> {
        self.at(of.start)..self.at(of.end)
    }
}

/// The pieces of [`inert_pieces`], without what leads their lines.
pub fn cleaned_pieces(text: &str) -> Vec<SharedString> {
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
    use super::{
        LEAD, Led, SHOWN_CHARACTERS, cleaned, cleaned_lines, cleaned_pieces, inert, inert_lines,
        inert_pieces, spoken,
    };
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

    #[test]
    fn a_line_with_letters_from_the_right_is_led_and_no_other() {
        covers!("SEC-128");
        assert_eq!(inert("a – 漢").as_ref(), "a – 漢");
        assert_eq!(inert("אב").as_ref(), "\u{200e}אב");
        assert_eq!(
            inert_lines("a\nאב\nb\n1 ג").as_ref(),
            "a\n\u{200e}אב\nb\n\u{200e}1 ג"
        );
        // One that is in the text itself is a mark that is seen, as before.
        assert_eq!(inert("\u{200e}אב").as_ref(), "\u{200e}□אב");
        assert_eq!(spoken("אב").as_ref(), "אב");
        let led = Led::new("a\nאב");
        assert_eq!((led.at(0), led.at(2), led.at(4)), (0, 5, 7));
        assert_eq!([0, 2, 3, 5, 7].map(|at| led.back(at)), [0, 2, 2, 2, 4]);
    }

    proptest! {
        #![proptest_config(config(256))]

        /// Every place of a text is found again from where it is drawn.
        #[test]
        fn the_places_of_what_is_drawn_are_those_of_the_text(text in hostile_text(200)) {
            covers!("SEC-128");
            covers!(P: "ARC-004");
            let text = cleaned_lines(&text);
            let led = Led::new(&text);
            for (at, c) in text.char_indices() {
                let drawn = led.at(at);
                prop_assert_eq!(led.back(drawn), at);
                prop_assert!(led.text.get(drawn..).is_some_and(|rest| rest.starts_with(c)));
            }
            prop_assert_eq!(led.back(led.text.len()), text.len());
        }

        /// Whatever the text is, what is drawn and what is said of it has no character that would
        /// misrepresent it, and what is drawn is no longer than one frame can lay out.
        #[test]
        fn any_text_is_drawn_and_said_inert(text in hostile_text(3_000)) {
            covers!("SEC-128");
            covers!(P: "ARC-004");
            let shown = cleaned(&text);
            prop_assert!(!shown.contains(must_escape));
            prop_assert!(shown.chars().count() <= SHOWN_CHARACTERS + 1);
            // Of what is drawn only the mark that leads a line is not in it.
            let drawn = inert(&text);
            let unled = drawn.strip_prefix(LEAD).unwrap_or(&drawn);
            prop_assert_eq!(unled, shown.as_ref());
            let said = spoken(&text);
            prop_assert!(!said.contains(must_escape));
            prop_assert_eq!(said.chars().count(), text.chars().count());
            let bad = |c: char| c != '\n' && must_escape(c);
            prop_assert!(!cleaned_lines(&text).contains(bad));
            let pieces = cleaned_pieces(&text);
            prop_assert!(pieces.iter().all(|it| it.chars().count() <= SHOWN_CHARACTERS));
            let whole = pieces.concat();
            prop_assert!(!whole.contains(bad));
            prop_assert_eq!(whole.chars().count(), text.chars().count());
        }
    }
}
