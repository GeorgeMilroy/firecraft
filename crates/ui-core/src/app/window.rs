//! What a desktop host shows and asks for outside the interface itself: the window's name and
//! sizes, and the words of a Mac's application menu.

use firecraft_i18n::tr;

use crate::tokens::breakpoint;

/// The smallest window, in points, at an interface scale of 100% (UX-042): the narrowest layout,
/// and as low as it still shows its bars and several rows.
pub const SMALLEST: [f32; 2] = [breakpoint::NARROWEST, breakpoint::SHORTEST];

/// The size of a new window, in points: the lower bound of the Expanded class wide, and low
/// enough for a small laptop.
pub const FIRST: [f32; 2] = [breakpoint::EXPANDED, breakpoint::MEDIUM];

/// The product's name, which is the window's title.
#[must_use]
pub fn name() -> String {
    tr!("FireCraft")
}

/// The items of the application menu that macOS shows (UX-007).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuWord {
    About,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
}

impl MenuWord {
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::About => tr!("About FireCraft"),
            Self::Hide => tr!("Hide FireCraft"),
            Self::HideOthers => tr!("Hide Others"),
            Self::ShowAll => tr!("Show All"),
            Self::Quit => tr!("Quit FireCraft"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FIRST, MenuWord, SMALLEST, name};
    use firecraft_testkit::covers;

    #[test]
    fn the_window_has_the_products_name_and_the_menu_a_word_for_each_item() {
        covers!("UX-007");
        assert_eq!(name(), "FireCraft");
        let words = [
            MenuWord::About,
            MenuWord::Hide,
            MenuWord::HideOthers,
            MenuWord::ShowAll,
            MenuWord::Quit,
        ]
        .map(MenuWord::label);
        assert_eq!(
            words,
            [
                "About FireCraft",
                "Hide FireCraft",
                "Hide Others",
                "Show All",
                "Quit FireCraft"
            ]
        );
        // A new window is never smaller than the smallest.
        assert_eq!(SMALLEST, [360.0, 320.0]);
        const { assert!(FIRST[0] >= SMALLEST[0] && FIRST[1] >= SMALLEST[1]) };
    }
}
