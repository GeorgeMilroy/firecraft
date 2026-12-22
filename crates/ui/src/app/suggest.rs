//! Draws the sign-ins found on this device, offered as suggestions (CON-126), which
//! [`firecraft_ui_core::app::suggest`] finds. Add connection's method chooser and first run show
//! them, on desktop only.

use egui::{RichText, Ui};
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;

use super::add::methods::{self, Availability, Method};
use super::screens::Screens;
use crate::components::Button;
use crate::fonts::{self, Type};
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;

pub(crate) use firecraft_ui_core::app::suggest::*;

/// The colors of the suggestions (UX-064): on Add connection's raised surface and on first
/// run's card.
pub const INKS: &[Ink] = &[TEXT, DATA];

/// A suggestion's sentence.
pub const TEXT: Ink = Ink::text(Token::Text, &[Token::Raised, Token::Surface]);

/// A path, as data.
pub const DATA: Ink = Ink::text(Token::TextSecondary, &[Token::Raised, Token::Surface]);

/// Whether suggestions are offered here: on desktop, where the Google Cloud CLI method is.
pub fn offered(screens: &Screens) -> bool {
    screens.platform == PlatformKind::Desktop
        && methods::availability(Method::Gcloud, screens.platform, &screens.capabilities)
            == Availability::Available
}

/// Draws the suggestions, if there are any, with a short heading; `blocked` says why none can
/// be chosen now. Returns the one chosen.
pub fn show(ui: &mut Ui, suggestions: &Suggestions, blocked: Option<&String>) -> Option<Chosen> {
    if !suggestions.any() {
        return None;
    }
    let palette = *Palette::of(ui.visuals().dark_mode);
    let mut chosen = None;
    ui.label(
        Type::Body
            .wrapped(tr!("Found on this computer"))
            .family(fonts::bold())
            .color(TEXT.color(&palette)),
    );
    ui.label(
        Type::Small
            .wrapped(tr!(
                "Nothing of these was run or read: each is used only once you confirm it in the \
                 next step."
            ))
            .color(TEXT.color(&palette)),
    );
    ui.add_space(space::XS);
    if let Some(location) = suggestions.gcloud() {
        ui.label(
            Type::Body
                .wrapped(tr!(
                    "The Google Cloud CLI, with its application default sign-in, at:"
                ))
                .color(TEXT.color(&palette)),
        );
        path(ui, location, &palette);
        if Button::new(tr!("Use the Google Cloud CLI found"))
            .disabled_if(blocked.cloned())
            .show(ui)
            .clicked()
        {
            chosen = Some(Chosen::Gcloud);
        }
        ui.add_space(space::S);
    }
    if let Some(file) = suggestions.key_file() {
        ui.label(
            Type::Body
                .wrapped(tr!(
                    "The service account key file that GOOGLE_APPLICATION_CREDENTIALS names:"
                ))
                .color(TEXT.color(&palette)),
        );
        path(ui, file, &palette);
        if Button::new(tr!("Use the key file found"))
            .disabled_if(blocked.cloned())
            .show(ui)
            .clicked()
        {
            chosen = Some(Chosen::KeyFile(file.to_owned()));
        }
        ui.add_space(space::S);
    }
    chosen
}

/// A path, in full, as data that can be selected.
pub fn path(ui: &mut Ui, text: &str, palette: &Palette) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .text_style(Type::Mono.style())
                .color(DATA.color(palette)),
        )
        .selectable(true)
        .wrap(),
    );
}
