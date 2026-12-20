//! The Settings screen (UX-164): one searchable page with the sections Appearance, Behavior,
//! Safety, Privacy, Data and About. Each setting shows its default and a reset.
//!
//! Only settings that work appear. A section with none yet says so; there are no placeholder
//! controls. The search matches, whatever the case, a setting's name, description, default and
//! the names of its choices, and a section's title, which shows the whole section.

use egui::{Align, Ui};
use firecraft_i18n::tr;
use firecraft_ports::PortKind;

use super::preferences::{MotionChoice, Preferences};
use super::screens::Screens;
use super::{about, capability, view};
use crate::appearance::{Appearance, Density, ThemeChoice};
use crate::components::chip::Status;
use crate::components::choice::segmented;
use crate::components::feedback;
use crate::components::layout::card;
use crate::components::{Button, IconButton, TextField};
use crate::fonts::{self, Type};
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::Ink;
use crate::tokens::{self, space};

/// The colors of the Settings screen (UX-064).
pub const INKS: &[Ink] = &[PAGE_TITLE, LABEL, DESCRIPTION, VALUE];
const PAGE_TITLE: Ink = Ink::text(Token::Text, &[Token::Canvas]);
const LABEL: Ink = Ink::text(Token::Text, &[Token::Surface]);
/// A setting's description and its default.
const DESCRIPTION: Ink = Ink::text(Token::TextSecondary, &[Token::Surface]);
/// The current interface scale between its buttons.
const VALUE: Ink = Ink::text(Token::Text, &[Token::Surface]);

/// The sections of the screen, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Behavior,
    Safety,
    Privacy,
    Data,
    About,
}

impl Section {
    pub const ALL: [Self; 6] = [
        Self::Appearance,
        Self::Behavior,
        Self::Safety,
        Self::Privacy,
        Self::Data,
        Self::About,
    ];

    #[must_use]
    pub fn title(self) -> String {
        match self {
            Self::Appearance => tr!("Appearance"),
            Self::Behavior => tr!("Behavior"),
            Self::Safety => tr!("Safety"),
            Self::Privacy => tr!("Privacy"),
            Self::Data => tr!("Data"),
            Self::About => tr!("About"),
        }
    }

    /// What a section without settings says, or what About is about, for the search.
    fn summary(self) -> String {
        match self {
            Self::Appearance => String::new(),
            Self::Behavior => tr!("There are no behavior settings in this version yet."),
            Self::Safety => tr!("There are no safety settings in this version yet."),
            Self::Privacy => tr!(
                "There are no privacy settings in this version yet. FireCraft sends nothing \
                 anywhere by itself."
            ),
            Self::Data => tr!("There are no data settings in this version yet."),
            Self::About => tr!("Version, build, licenses and the trademark notice."),
        }
    }

    const fn settings(self) -> &'static [Setting] {
        match self {
            Self::Appearance => &Setting::ALL,
            Self::Behavior | Self::Safety | Self::Privacy | Self::Data | Self::About => &[],
        }
    }
}

/// The settings that work in M0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Theme,
    Density,
    Scale,
    Motion,
}

impl Setting {
    pub const ALL: [Self; 4] = [Self::Theme, Self::Density, Self::Scale, Self::Motion];

    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Theme => tr!("Theme"),
            Self::Density => tr!("Density"),
            Self::Scale => tr!("Interface scale"),
            Self::Motion => tr!("Motion"),
        }
    }

    fn description(self) -> String {
        match self {
            Self::Theme => tr!("Light, dark, or the same as your system, changing when it does."),
            Self::Density => tr!("How tall rows and controls are."),
            Self::Scale => tr!(
                "How large everything is, on top of your display's own scale. The zoom \
                 shortcuts change it too."
            ),
            Self::Motion => tr!(
                "Whether transitions play. Your system can ask for less motion; a choice here \
                 wins over it."
            ),
        }
    }

    fn reset_label(self) -> String {
        match self {
            Self::Theme => tr!("Reset theme"),
            Self::Density => tr!("Reset density"),
            Self::Scale => tr!("Reset interface scale"),
            Self::Motion => tr!("Reset motion"),
        }
    }

    /// The setting's value in `preferences`, in words.
    fn value_text(self, preferences: &Preferences) -> String {
        match self {
            Self::Theme => theme_name(preferences.theme),
            Self::Density => density_name(preferences.density),
            Self::Scale => percent(preferences.scale),
            Self::Motion => motion_name(preferences.motion),
        }
    }

    fn is_default(self, preferences: &Preferences) -> bool {
        let default = Preferences::default();
        match self {
            Self::Theme => preferences.theme == default.theme,
            Self::Density => preferences.density == default.density,
            Self::Scale => {
                (scale_of(preferences) - scale_of(&default)).abs()
                    < tokens::scale::STEP * shape_half()
            }
            Self::Motion => preferences.motion == default.motion,
        }
    }

    fn reset(self, preferences: &mut Preferences) {
        let default = Preferences::default();
        match self {
            Self::Theme => preferences.theme = default.theme,
            Self::Density => preferences.density = default.density,
            Self::Scale => preferences.scale = default.scale,
            Self::Motion => preferences.motion = default.motion,
        }
    }

    /// The names of the setting's choices, as its control shows them.
    fn choice_names(self) -> Vec<String> {
        match self {
            Self::Theme => THEMES.map(theme_name).to_vec(),
            Self::Density => DENSITIES.map(density_name).to_vec(),
            Self::Motion => MOTIONS.map(motion_name).to_vec(),
            Self::Scale => vec![
                tr!("Smaller interface"),
                tr!("Larger interface"),
                percent(tokens::scale::MIN),
                percent(tokens::scale::DEFAULT),
                percent(tokens::scale::MAX),
            ],
        }
    }

    /// Whether the search `query` (in lower case) finds this setting: in its name, its
    /// description, its default or the name of any of its choices, whatever their case. A
    /// section's title is matched by [`visible`].
    fn matches(self, query: &str) -> bool {
        let default = Preferences::default();
        [self.label(), self.description(), self.value_text(&default)]
            .into_iter()
            .chain(self.choice_names())
            .any(|text| text.to_lowercase().contains(query))
    }
}

/// The choices of each setting with a fixed set of them, in the order their control shows them.
const THEMES: [ThemeChoice; 3] = [ThemeChoice::Light, ThemeChoice::Dark, ThemeChoice::System];
const DENSITIES: [Density; 2] = [Density::Comfortable, Density::Compact];
const MOTIONS: [MotionChoice; 3] = [
    MotionChoice::System,
    MotionChoice::Full,
    MotionChoice::Reduced,
];

const fn shape_half() -> f32 {
    tokens::shape::HALF
}

fn scale_of(preferences: &Preferences) -> f32 {
    Appearance {
        scale: preferences.scale,
        ..Appearance::default()
    }
    .clamped_scale()
}

fn percent(scale: f32) -> String {
    let scale = Appearance {
        scale,
        ..Appearance::default()
    }
    .clamped_scale();
    tr!("{percent}%", percent = (scale * tokens::PERCENT).round())
}

fn theme_name(theme: ThemeChoice) -> String {
    match theme {
        ThemeChoice::Light => tr!("Light"),
        ThemeChoice::Dark => tr!("Dark"),
        ThemeChoice::System => tr!(context: "theme", "System"),
    }
}

fn density_name(density: Density) -> String {
    match density {
        Density::Comfortable => tr!("Comfortable"),
        Density::Compact => tr!("Compact"),
    }
}

fn motion_name(motion: MotionChoice) -> String {
    match motion {
        MotionChoice::System => tr!("Follow the system"),
        MotionChoice::Full => tr!("Full"),
        MotionChoice::Reduced => tr!("Reduced"),
    }
}

/// What the search shows of a section: all of it, some settings, or nothing.
fn visible(section: Section, query: &str) -> Option<Vec<Setting>> {
    let settings = section.settings();
    if query.is_empty()
        || section.title().to_lowercase().contains(query)
        || section.summary().to_lowercase().contains(query)
    {
        return Some(settings.to_vec());
    }
    let found = settings
        .iter()
        .copied()
        .filter(|setting| setting.matches(query))
        .collect::<Vec<_>>();
    (!found.is_empty()).then_some(found)
}

/// Draws the Settings screen.
pub fn show(ui: &mut Ui, screens: &mut Screens) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let jump_to_about = core::mem::take(&mut screens.about_requested);
    if jump_to_about {
        screens.search.clear();
    }
    ui.label(
        Type::Title
            .wrapped(tr!("Settings"))
            .color(PAGE_TITLE.color(&palette)),
    );
    ui.add_space(space::S);
    let _ = TextField::search(tr!("Search settings"), &mut screens.search).show(ui);
    ui.add_space(space::S);
    // M0 has no store yet: say that the settings last for this session, and why.
    if capability::notice(
        ui,
        &screens.capabilities,
        PortKind::KvStore,
        None,
        &tr!("Keeping your settings after FireCraft closes"),
    ) {
        ui.add_space(space::S);
    }
    let query = screens.search.trim().to_lowercase();
    let mut shown = 0_usize;
    for section in Section::ALL {
        let Some(settings) = visible(section, &query) else {
            continue;
        };
        shown = shown.saturating_add(1);
        ui.add_space(space::M);
        let response = ui.scope(|ui| {
            card(ui, Some(&section.title()), |ui| {
                ui.set_width(ui.available_width());
                if section == Section::About {
                    about::show(ui, screens);
                } else if settings.is_empty() {
                    ui.label(
                        Type::Body
                            .wrapped(section.summary())
                            .color(DESCRIPTION.color(&palette)),
                    );
                } else {
                    for setting in settings {
                        ui.add_space(space::S);
                        row(ui, screens, setting);
                    }
                }
            });
        });
        if jump_to_about && section == Section::About {
            ui.scroll_to_rect(response.response.rect, Some(Align::TOP));
        }
    }
    if shown == 0 {
        view::nothing_yet(
            ui,
            Icon::Search,
            &tr!(
                "No setting matches “{query}”",
                query = screens.search.trim()
            ),
            &tr!("Try another word, or show every setting."),
        );
        ui.vertical_centered(|ui| {
            if Button::new(tr!("Show every setting")).show(ui).clicked() {
                screens.search.clear();
            }
        });
    }
}

/// One setting: its name and description, its control, its default and a reset.
fn row(ui: &mut Ui, screens: &mut Screens, setting: Setting) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let mut preferences = screens.preferences;
    ui.label(
        Type::Body
            .wrapped(setting.label())
            .family(fonts::semibold())
            .color(LABEL.color(&palette)),
    );
    ui.label(
        Type::Small
            .wrapped(setting.description())
            .color(DESCRIPTION.color(&palette)),
    );
    if setting == Setting::Motion && screens.system.motion.is_none() {
        // The host could not read the system's setting (a system whose setting it does not read
        // yet, a browser without media queries, or a call that failed): say what following it
        // means then. Where the setting is read, there is nothing to say.
        feedback::banner(
            ui,
            Status::Info,
            &capability::unavailable(
                &tr!("Reading the system's reduced-motion setting"),
                &tr!("FireCraft could not read it here, so “Follow the system” means full motion"),
            ),
            None,
        );
    }
    match setting {
        Setting::Theme => {
            let choices = THEMES;
            let names = choices.map(theme_name).to_vec();
            let mut index = choices
                .iter()
                .position(|choice| *choice == preferences.theme)
                .unwrap_or_default();
            let _ = segmented(ui, &setting.label(), &mut index, &names, None);
            if let Some(choice) = choices.get(index) {
                preferences.theme = *choice;
            }
        }
        Setting::Density => {
            let choices = DENSITIES;
            let names = choices.map(density_name).to_vec();
            let mut index = choices
                .iter()
                .position(|choice| *choice == preferences.density)
                .unwrap_or_default();
            let _ = segmented(ui, &setting.label(), &mut index, &names, None);
            if let Some(choice) = choices.get(index) {
                preferences.density = *choice;
            }
        }
        Setting::Motion => {
            let choices = MOTIONS;
            let names = choices.map(motion_name).to_vec();
            let mut index = choices
                .iter()
                .position(|choice| *choice == preferences.motion)
                .unwrap_or_default();
            let _ = segmented(ui, &setting.label(), &mut index, &names, None);
            if let Some(choice) = choices.get(index) {
                preferences.motion = *choice;
            }
        }
        Setting::Scale => scale_control(ui, &mut preferences),
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(
            Type::Small
                .wrapped(tr!(
                    "Default: {value}",
                    value = setting.value_text(&Preferences::default())
                ))
                .color(DESCRIPTION.color(&palette)),
        );
        let mut reset = Button::quiet(setting.reset_label());
        if setting.is_default(&preferences) {
            reset = reset.disabled(tr!("It is already the default"));
        }
        if reset.show(ui).clicked() {
            setting.reset(&mut preferences);
        }
    });
    screens.set_preferences(preferences);
}

/// The interface scale: smaller and larger by one step, with the current scale between.
fn scale_control(ui: &mut Ui, preferences: &mut Preferences) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    let mut appearance = Appearance {
        scale: preferences.scale,
        ..Appearance::default()
    };
    let scale = appearance.clamped_scale();
    ui.horizontal(|ui| {
        let mut smaller = IconButton::new(Icon::Minus, tr!("Smaller interface"));
        if scale <= tokens::scale::MIN {
            smaller = smaller.disabled(tr!("This is the smallest scale"));
        }
        if smaller.show(ui).clicked() {
            appearance.zoom_out();
        }
        ui.label(
            Type::Body
                .wrapped(percent(scale))
                .color(VALUE.color(&palette)),
        );
        let mut larger = IconButton::new(Icon::Plus, tr!("Larger interface"));
        if scale >= tokens::scale::MAX {
            larger = larger.disabled(tr!("This is the largest scale"));
        }
        if larger.show(ui).clicked() {
            appearance.zoom_in();
        }
    });
    preferences.scale = appearance.scale;
}
