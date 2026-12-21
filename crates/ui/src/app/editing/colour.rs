//! A connection's colour (CON-112): eight colours, each a token of the design system
//! (`connection-1` to `connection-8`), none chosen by default.
//!
//! The colour is a mark drawn beside the environment tag, never in its place (SEC-051), and a
//! colour alone is not information (UX-120): every mark has the colour's name as its
//! accessible name, and wherever the name of a connection is read, the colour's name follows.

use egui::accesskit::Role;
use egui::{Response, Sense, Ui, Vec2};
use firecraft_i18n::tr;

use crate::a11y;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, shape};

/// Everything a connection's colour mark sits on: Home's entries and the overview, the
/// switcher's menu and its hovered item, the settings dialog, and a selected row.
const GROUNDS: &[Token] = &[
    Token::Canvas,
    Token::Surface,
    Token::Raised,
    Token::Hover,
    Token::Selected,
];

/// The colours of the marks (UX-064): each one, as a meaningful graphic, on every ground.
pub const INKS: &[Ink] = &[C1, C2, C3, C4, C5, C6, C7, C8];
const C1: Ink = Ink::graphic(Token::Connection1, GROUNDS);
const C2: Ink = Ink::graphic(Token::Connection2, GROUNDS);
const C3: Ink = Ink::graphic(Token::Connection3, GROUNDS);
const C4: Ink = Ink::graphic(Token::Connection4, GROUNDS);
const C5: Ink = Ink::graphic(Token::Connection5, GROUNDS);
const C6: Ink = Ink::graphic(Token::Connection6, GROUNDS);
const C7: Ink = Ink::graphic(Token::Connection7, GROUNDS);
const C8: Ink = Ink::graphic(Token::Connection8, GROUNDS);

/// The colours a connection can have, as the engine numbers them.
pub(crate) const CHOICES: [u8; 8] = tokens::CONNECTION_COLOURS;

/// The inks of the colours, in the order of [`CHOICES`].
const IN_ORDER: [Ink; 8] = [C1, C2, C3, C4, C5, C6, C7, C8];

/// The names of the colours, as people say them, in the order of [`CHOICES`].
const NAMES: [fn() -> String; 8] = [
    || tr!(context: "colour", "Cyan"),
    || tr!(context: "colour", "Violet"),
    || tr!(context: "colour", "Magenta"),
    || tr!(context: "colour", "Pink"),
    || tr!(context: "colour", "Lime"),
    || tr!(context: "colour", "Teal"),
    || tr!(context: "colour", "Sand"),
    || tr!(context: "colour", "Grey"),
];

/// The place of the colour `colour` among [`CHOICES`], or `None` for a number that is not one.
fn place(colour: u8) -> Option<usize> {
    CHOICES.iter().position(|choice| *choice == colour)
}

/// The ink of the colour `colour`, or `None` for a number that is not a colour.
fn ink(colour: u8) -> Option<Ink> {
    place(colour).and_then(|place| IN_ORDER.get(place).copied())
}

/// The name of the colour `colour`, as people say it; "No colour" for none.
pub(crate) fn name(colour: u8) -> String {
    place(colour)
        .and_then(|place| NAMES.get(place))
        .map_or_else(|| tr!(context: "colour", "No colour"), |name| name())
}

/// `before`, the name of a connection as read aloud, followed by its colour when it has one.
pub(crate) fn named(before: String, colour: Option<u8>) -> String {
    match colour.filter(|colour| ink(*colour).is_some()) {
        Some(colour) => tr!(
            "{before}, colour {colour}",
            before = before,
            colour = name(colour)
        ),
        None => before,
    }
}

/// Paints the mark of `colour` in `rect`.
pub(crate) fn paint(ui: &Ui, rect: egui::Rect, colour: u8) {
    let Some(ink) = ink(colour) else {
        return;
    };
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.painter().circle_filled(
        rect.center(),
        rect.width() * shape::HALF,
        ink.color(&palette),
    );
}

/// The mark of `colour`, with the colour's name as its accessible name, or nothing for a
/// connection without a colour.
pub(crate) fn mark(ui: &mut Ui, colour: Option<u8>) -> Option<Response> {
    let colour = colour.filter(|colour| ink(*colour).is_some())?;
    let size = tokens::icon::XS;
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint(ui, rect, colour);
    let label = tr!("Colour {colour}", colour = name(colour));
    a11y::node(&response, |node| {
        node.set_role(Role::Image);
        node.set_label(label.as_str());
        node.set_bounds(a11y::bounds(rect));
    });
    Some(response)
}

/// The mark of `colour` for a place that names the colour in words beside it: hidden from
/// assistive technology, which reads the words.
pub(crate) fn swatch(ui: &mut Ui, colour: u8) {
    let size = tokens::icon::S;
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint(ui, rect, colour);
    // Hidden from a screen reader, which reads the option's name; its place is kept, so that
    // where it is drawn can be checked.
    a11y::node(&response, |node| {
        node.set_hidden();
        node.set_bounds(a11y::bounds(rect));
    });
}
