//! The sign-ins found on this device, offered as suggestions (CON-126): the Google Cloud CLI
//! with its Application Default Credentials, and the key file `GOOGLE_APPLICATION_CREDENTIALS`
//! names. Add connection's method chooser and first run show them, on desktop only.
//!
//! Finding them is `connections.detect_gcloud`, which looks by path only: it runs no program,
//! contacts no host and reads no file's contents. Choosing a suggestion leads to its method
//! with the path shown, and nothing is run or read before the user confirms there: the Google
//! Cloud CLI's location is confirmed by its full path (SEC-126), and the key file is read only
//! when the user asks for it, then judged as any key (CON-010, SEC-006).

use egui::{RichText, Ui};
use firecraft_engine::Invocation;
use firecraft_engine::commands::gcloud::{DetectGcloud, DetectOutput, DetectParams};
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;

use super::add::methods::{self, Availability, Method};
use super::kept::ended;
use super::screens::Screens;
use crate::components::Button;
use crate::fonts::{self, Type};
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::space;

/// The colors of the suggestions (UX-064): on Add connection's raised surface and on first
/// run's card.
pub const INKS: &[Ink] = &[TEXT, DATA];
/// A suggestion's sentence.
const TEXT: Ink = Ink::text(Token::Text, &[Token::Raised, Token::Surface]);
/// A path, as data.
const DATA: Ink = Ink::text(Token::TextSecondary, &[Token::Raised, Token::Surface]);

/// What the user chose among the suggestions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Chosen {
    /// The Google Cloud CLI's sign-in: its method, which examines the location found.
    Gcloud,
    /// The key file at this path, cleaned as the engine gives it: the key method, which reads
    /// it only when the user asks.
    KeyFile(String),
}

/// The suggestions, and the search for them.
#[derive(Default)]
pub(crate) struct Suggestions {
    looking: Option<Invocation<DetectOutput>>,
    found: Option<DetectOutput>,
}

impl Suggestions {
    /// Looks again for what the device holds, where suggestions are offered: on desktop, where
    /// the Google Cloud CLI can be run. What was found before stays shown until the answer.
    pub(crate) fn look(&mut self, screens_engine: &firecraft_engine::Invoker, offered: bool) {
        if !offered {
            self.found = None;
            return;
        }
        if let Some(looking) = self.looking.take() {
            looking.cancel();
        }
        self.looking = Some(screens_engine.call::<DetectGcloud>(DetectParams {}));
    }

    /// Takes in the search's answer. A search that failed offers nothing: the methods are
    /// there all the same.
    pub(crate) fn follow(&mut self) {
        if let Some(looking) = &mut self.looking
            && let Some(result) = ended(looking)
        {
            self.looking = None;
            self.found = result.ok();
        }
    }

    /// The Google Cloud CLI's location, when it was found with its Application Default
    /// Credentials.
    fn gcloud(&self) -> Option<&str> {
        let found = self.found.as_ref()?;
        if !found.application_default_credentials {
            return None;
        }
        found
            .found
            .as_ref()
            .map(|location| location.details.as_str())
    }

    /// The key file `GOOGLE_APPLICATION_CREDENTIALS` names, when a file is there.
    fn key_file(&self) -> Option<&str> {
        let file = self.found.as_ref()?.credentials_file.as_ref()?;
        file.exists.then_some(file.path.details.as_str())
    }

    /// Whether there is anything to suggest.
    pub(crate) fn any(&self) -> bool {
        self.gcloud().is_some() || self.key_file().is_some()
    }
}

/// Whether suggestions are offered here: on desktop, where the Google Cloud CLI method is.
pub(crate) fn offered(screens: &Screens) -> bool {
    screens.platform == PlatformKind::Desktop
        && methods::availability(Method::Gcloud, screens.platform, &screens.capabilities)
            == Availability::Available
}

/// Draws the suggestions, if there are any, with a short heading; `blocked` says why none can
/// be chosen now. Returns the one chosen.
pub(crate) fn show(
    ui: &mut Ui,
    suggestions: &Suggestions,
    blocked: Option<&String>,
) -> Option<Chosen> {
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
fn path(ui: &mut Ui, text: &str, palette: &Palette) {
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
