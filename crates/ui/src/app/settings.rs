//! The Settings screen (UX-164): one searchable page with the sections Appearance, Behavior,
//! Safety, Privacy, Data and About. Each setting shows its default and a reset.
//!
//! Only settings that work appear. A section with none yet says so; there are no placeholder
//! controls. The search matches, whatever the case, a setting's name, description, default and
//! the names of its choices, and a section's title, which shows the whole section.
//!
//! The settings are kept through the engine ([`super::kept`]). While the local store is not
//! open for writing, they last for the session, and the screen says so once, with the reason; a
//! change the engine refused goes back to what is saved, and its row says why.

use egui::{Align, Context, Id, Ui};
use firecraft_engine::commands::settings::{Reset, ResetParams, SettingsOutput};
use firecraft_engine::settings::{ClockFormat, TimeZone};
use firecraft_engine::{CONFIRMATION_REQUIRED, Invocation};
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;

use firecraft_ui_core::app::confirming::Question;

use super::action::Action;
use super::preferences::{MotionChoice, Preferences};
use super::screens::Screens;
use super::shell::Via;
use super::{about, capability, data, stored, view};
use crate::appearance::{Appearance, Density, ThemeChoice};
use crate::components::chip::Status;
use crate::components::choice::{segmented, switch};
use crate::components::feedback;
use crate::components::layout::card;
use crate::components::overlay::{self, Answer, Confirmation, Overlay};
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
            Self::Behavior => String::new(),
            Self::Safety => tr!("There are no safety settings in this version yet."),
            Self::Privacy => tr!(
                "There are no privacy settings in this version yet. The privacy statement below \
                 says what leaves your device, to which host, and when."
            ),
            Self::Data => tr!(
                "What FireCraft saved on this device, how to clear it, erase all of it, and \
                 export or import your settings."
            ),
            Self::About => tr!("Version, build, licenses and the trademark notice."),
        }
    }

    const fn settings(self) -> &'static [Setting] {
        match self {
            Self::Appearance => &APPEARANCE,
            Self::Behavior => &BEHAVIOR,
            Self::Safety | Self::Privacy | Self::Data | Self::About => &[],
        }
    }

    /// The engine's section of the same settings, for a section that holds any (LOC-051).
    #[must_use]
    pub const fn kept_as(self) -> Option<firecraft_engine::settings::Section> {
        match self {
            Self::Appearance => Some(firecraft_engine::settings::Section::Appearance),
            Self::Behavior => Some(firecraft_engine::settings::Section::Behavior),
            Self::Safety | Self::Privacy | Self::Data | Self::About => None,
        }
    }
}

/// Resetting the settings, all or one section's, to their defaults (LOC-051): asked, confirmed
/// in a dialog, then sent as `settings.reset`, which leaves connections, credentials and every
/// other saved record as they are. While the store is not open for writing, the session's
/// settings are reset and nothing is sent.
#[derive(Default)]
pub(crate) struct Resetting {
    overlay: Overlay,
    /// What the dialog asks about: every setting (`None`) or one section's.
    asked: Option<Option<Section>>,
    /// What the dialog last drew (SEC-131).
    question: Question,
    running: Option<Invocation<SettingsOutput>>,
    /// What the last reset came to, for the banner at the top of Settings.
    outcome: Option<(Status, String)>,
}

impl Resetting {
    /// Opens the confirmation for `section`, or for every setting; `opener` gets the focus back
    /// when it closes.
    pub(crate) fn ask(&mut self, section: Option<Section>, opener: Option<Id>) {
        self.asked = Some(section);
        self.overlay.open_for(opener);
    }

    /// Takes in the end of the reset on its way, without waiting.
    fn follow(&mut self) {
        if let Some(running) = &mut self.running
            && let Some(result) = super::kept::ended(running)
        {
            self.running = None;
            self.outcome = Some(match result {
                Ok(_) => (
                    Status::Success,
                    tr!("The settings are back to their defaults."),
                ),
                // The settings changed between the question and the answer, so that the engine
                // wants something confirmed that the user was not asked: nothing is confirmed
                // for them.
                Err(error) if error.code() == CONFIRMATION_REQUIRED => (
                    Status::Warning,
                    tr!(
                        "The settings changed while you were asked, so they were not reset. \
                         Reset them again to see what it changes now."
                    ),
                ),
                Err(error) => {
                    let report = view::report(&error, &tr!("The settings were not reset."));
                    (
                        Status::Danger,
                        tr!(
                            "{message} {category}: {next_step}",
                            message = report.message,
                            category = report.category,
                            next_step = report.next_step
                        ),
                    )
                }
            });
        }
    }
}

/// The settings `section` resets, or every setting the interface shows.
fn reset_scope(section: Option<Section>) -> Vec<Setting> {
    match section {
        Some(section) => section.settings().to_vec(),
        None => Setting::ALL.to_vec(),
    }
}

/// The confirmation of a change of a setting that weakens a protection (SEC-131), while the
/// engine waits for one: Cancel keeps the saved value.
fn change_dialog(ctx: &Context, screens: &mut Screens) {
    let Some(statement) = screens.store.asked() else {
        // What was asked about weakens nothing any more: there is nothing to ask.
        if screens.changing.is_open() {
            screens.changing.close(ctx);
        }
        return;
    };
    if !screens.changing.is_open() {
        screens.changing.open_for(ctx.memory(egui::Memory::focused));
    }
    let count = statement.changes.len();
    let confirmation = Confirmation {
        title: tr!(
            one: "Change this setting?",
            other: "Change these {count} settings?",
            count = count,
        ),
        message: tr!("This makes FireCraft less safe, or changes what it keeps on this device:"),
        changes: statement.lines(),
        note: statement.deletes(),
        target: None,
        environment: None,
        confirm: tr!(
            one: "Change setting",
            other: "Change {count} settings",
            count = count,
        ),
        icon: None,
    };
    let id = Id::unique(crate::ident!("settings-change-dialog"));
    match overlay::confirmation(ctx, id, &confirmation, &mut screens.changing) {
        Answer::Waiting => screens.store.asked_with(&statement, false),
        Answer::Confirmed => screens.store.asked_with(&statement, true),
        Answer::Cancelled => screens.store.cancel_asked(),
    }
}

/// The confirmation of a reset (LOC-051), while it is asked for. It names each change that
/// weakens a protection, as the engine judges them, with its old and new value (SEC-131).
pub(crate) fn dialogs(ctx: &Context, screens: &mut Screens) {
    change_dialog(ctx, screens);
    screens.resetting.follow();
    let Some(section) = screens.resetting.asked else {
        return;
    };
    let statement = screens
        .store
        .reset_statement(section.and_then(Section::kept_as));
    let deletes = statement.deletes();
    let (title, body) = match section {
        // Lowering a limit deletes saved data, so the sentence does not say that all of it stays.
        None if deletes.is_some() => (
            tr!("Reset all settings?"),
            tr!(
                "Every setting goes back to its default. Your connections and credentials stay as \
                 they are."
            ),
        ),
        None => (
            tr!("Reset all settings?"),
            tr!(
                "Every setting goes back to its default. Your connections, credentials and \
                 other saved data stay as they are."
            ),
        ),
        Some(section) => (
            tr!("Reset the {section} settings?", section = section.title()),
            tr!(
                "Every {section} setting goes back to its default. Your other settings, \
                 connections, credentials and other saved data stay as they are.",
                section = section.title()
            ),
        ),
    };
    let answer = overlay::decision(
        ctx,
        Id::unique(crate::ident!("settings-reset-dialog")),
        &title,
        &mut screens.resetting.overlay,
        |ui| {
            let palette = *Palette::of(ui.visuals().dark_mode);
            ui.label(
                Type::Body
                    .wrapped(body.as_str())
                    .color(LABEL.color(&palette)),
            );
            if statement.is_empty() {
                return;
            }
            ui.add_space(space::S);
            overlay::changes(
                ui,
                &tr!("This makes FireCraft less safe, or changes what it keeps on this device:"),
                &statement.lines(),
                deletes.as_deref(),
            );
        },
        |ui, first| {
            let cancel = Button::new(tr!("Cancel")).show(ui);
            if first {
                cancel.request_focus();
            }
            let confirm = Button::primary(tr!("Reset settings")).show(ui);
            (confirm.clicked(), cancel.clicked())
        },
    );
    if !screens.resetting.overlay.is_open() {
        // Closed by Escape or the backdrop: nothing changes.
        screens.resetting.asked = None;
        screens.resetting.question.close();
        return;
    }
    let (pressed, cancelled) = answer.unwrap_or_default();
    // A press on a dialog that did not yet say what this one says confirms nothing: it asks again.
    let confirmed = screens
        .resetting
        .question
        .confirms(statement.stated(), pressed);
    if confirmed {
        let scope = reset_scope(section);
        screens.drafts.retain(|(draft, _)| !scope.contains(draft));
        screens.resetting.outcome = None;
        if screens.store.keeps() {
            screens.resetting.running = Some(screens.engine.call_confirming::<Reset>(
                ResetParams {
                    section: section.and_then(Section::kept_as),
                },
                // What the dialog just named, and nothing else.
                statement.into_given(),
            ));
        } else {
            // The settings last for this session: reset them here, as the engine would.
            let mut preferences = screens.preferences;
            for setting in scope {
                setting.reset(&mut preferences);
            }
            screens.set_preferences(preferences);
            screens.resetting.outcome = Some((
                Status::Success,
                tr!("The settings are back to their defaults."),
            ));
        }
    }
    if confirmed || cancelled {
        screens.resetting.overlay.close(ctx);
        screens.resetting.question.close();
        screens.resetting.asked = None;
    }
}

/// The settings of Appearance: how the interface looks, and how dates and times are shown
/// (UX-212, ARC-072).
const APPEARANCE: [Setting; 6] = [
    Setting::Theme,
    Setting::Density,
    Setting::Scale,
    Setting::Motion,
    Setting::TimeZone,
    Setting::Clock,
];

/// The settings of Behavior: emulator discovery (CON-117, CON-118).
const BEHAVIOR: [Setting; 3] = [Setting::FindEmulators, Setting::HubPort, Setting::UiPort];

/// The settings the interface shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Setting {
    Theme,
    Density,
    Scale,
    Motion,
    TimeZone,
    Clock,
    FindEmulators,
    HubPort,
    UiPort,
}

impl Setting {
    pub const ALL: [Self; 9] = [
        Self::Theme,
        Self::Density,
        Self::Scale,
        Self::Motion,
        Self::TimeZone,
        Self::Clock,
        Self::FindEmulators,
        Self::HubPort,
        Self::UiPort,
    ];

    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Theme => tr!("Theme"),
            Self::Density => tr!("Density"),
            Self::Scale => tr!("Interface scale"),
            Self::Motion => tr!("Motion"),
            Self::TimeZone => tr!("Time zone"),
            Self::Clock => tr!("Clock"),
            Self::FindEmulators => tr!("Find emulators at start"),
            Self::HubPort => tr!("Emulator Hub port"),
            Self::UiPort => tr!("Emulator UI port"),
        }
    }

    /// Whether the setting exists on `platform`: the web app never looks for emulators at
    /// start (CON-117).
    pub(crate) const fn applies(self, platform: PlatformKind) -> bool {
        !matches!((self, platform), (Self::FindEmulators, PlatformKind::Web))
    }

    /// Why the setting is not on `platform`, in the words of the other sentences that say a
    /// feature is missing here and why (PRD-003); `None` where it is. Settings shows it in the
    /// setting's place.
    fn why_not_here(self, platform: PlatformKind) -> Option<String> {
        if self.applies(platform) {
            return None;
        }
        // Only finding emulators at start is missing anywhere: on the web, where a browser may
        // ask the user before a page reaches this computer (CON-030, CON-117).
        Some(capability::unavailable(
            &self.label(),
            &tr!(
                "a browser may ask you for permission before a web page reaches this computer, \
                 so the web app looks for emulators only when you ask"
            ),
        ))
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
            Self::TimeZone => tr!("The time zone FireCraft shows dates and times in."),
            Self::Clock => tr!("Whether times are shown with a 12-hour or a 24-hour clock."),
            Self::FindEmulators => tr!(
                "When FireCraft starts, look for emulators running on this computer and list \
                 them. Nothing is added by itself, and nothing but this computer is asked."
            ),
            Self::HubPort => {
                tr!("The port of the Emulator Hub that FireCraft asks when it looks for emulators.")
            }
            Self::UiPort => {
                tr!("The port of the Emulator UI that FireCraft asks when it looks for emulators.")
            }
        }
    }

    fn reset_label(self) -> String {
        match self {
            Self::Theme => tr!("Reset theme"),
            Self::Density => tr!("Reset density"),
            Self::Scale => tr!("Reset interface scale"),
            Self::Motion => tr!("Reset motion"),
            Self::TimeZone => tr!("Reset time zone"),
            Self::Clock => tr!("Reset clock"),
            Self::FindEmulators => tr!("Reset finding emulators at start"),
            Self::HubPort => tr!("Reset Emulator Hub port"),
            Self::UiPort => tr!("Reset Emulator UI port"),
        }
    }

    /// The setting's value in `preferences`, in words.
    pub(crate) fn value_text(self, preferences: &Preferences) -> String {
        match self {
            Self::Theme => theme_name(preferences.theme),
            Self::Density => density_name(preferences.density),
            Self::Scale => percent(preferences.scale),
            Self::Motion => motion_name(preferences.motion),
            Self::TimeZone => time_zone_name(preferences.time_zone),
            Self::Clock => clock_name(preferences.clock),
            Self::FindEmulators => on_off(preferences.find_emulators_at_start),
            Self::HubPort => preferences.emulator_hub_port.to_string(),
            Self::UiPort => preferences.emulator_ui_port.to_string(),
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
            Self::TimeZone => preferences.time_zone == default.time_zone,
            Self::Clock => preferences.clock == default.clock,
            Self::FindEmulators => {
                preferences.find_emulators_at_start == default.find_emulators_at_start
            }
            Self::HubPort => preferences.emulator_hub_port == default.emulator_hub_port,
            Self::UiPort => preferences.emulator_ui_port == default.emulator_ui_port,
        }
    }

    fn reset(self, preferences: &mut Preferences) {
        let default = Preferences::default();
        match self {
            Self::Theme => preferences.theme = default.theme,
            Self::Density => preferences.density = default.density,
            Self::Scale => preferences.scale = default.scale,
            Self::Motion => preferences.motion = default.motion,
            Self::TimeZone => preferences.time_zone = default.time_zone,
            Self::Clock => preferences.clock = default.clock,
            Self::FindEmulators => {
                preferences.find_emulators_at_start = default.find_emulators_at_start;
            }
            Self::HubPort => preferences.emulator_hub_port = default.emulator_hub_port,
            Self::UiPort => preferences.emulator_ui_port = default.emulator_ui_port,
        }
    }

    /// The names of the setting's choices, as its control shows them.
    fn choice_names(self) -> Vec<String> {
        match self {
            Self::Theme => THEMES.map(theme_name).to_vec(),
            Self::Density => DENSITIES.map(density_name).to_vec(),
            Self::Motion => MOTIONS.map(motion_name).to_vec(),
            Self::TimeZone => TIME_ZONES.map(time_zone_name).to_vec(),
            Self::Clock => CLOCKS.map(clock_name).to_vec(),
            Self::FindEmulators => vec![on_off(true), on_off(false)],
            Self::HubPort | Self::UiPort => Vec::new(),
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
const TIME_ZONES: [TimeZone; 2] = [TimeZone::System, TimeZone::Utc];
const CLOCKS: [ClockFormat; 3] = [
    ClockFormat::System,
    ClockFormat::TwelveHour,
    ClockFormat::TwentyFourHour,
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

fn time_zone_name(time_zone: TimeZone) -> String {
    match time_zone {
        TimeZone::System => tr!("Your system's time zone"),
        TimeZone::Utc => tr!("UTC"),
    }
}

fn clock_name(clock: ClockFormat) -> String {
    match clock {
        ClockFormat::System => tr!(context: "clock", "As your system shows it"),
        ClockFormat::TwelveHour => tr!("12-hour"),
        ClockFormat::TwentyFourHour => tr!("24-hour"),
    }
}

pub(crate) fn on_off(on: bool) -> String {
    if on { tr!("On") } else { tr!("Off") }
}

/// What the search shows of a section: all of it, some settings, or nothing. A setting that is
/// not on this platform is in it too: its place says why (PRD-003).
fn visible(section: Section, query: &str) -> Option<Vec<Setting>> {
    let settings = section.settings().to_vec();
    if query.is_empty()
        || section.title().to_lowercase().contains(query)
        || (!section.summary().is_empty() && section.summary().to_lowercase().contains(query))
    {
        return Some(settings);
    }
    let found = settings
        .into_iter()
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
    if let Some((status, text)) = &screens.resetting.outcome {
        feedback::banner(ui, *status, text, None);
        ui.add_space(space::S);
    }
    let all = Action::ResetSettings(None);
    let mut reset_all = Button::quiet(all.title()).icon(Icon::Undo);
    if screens.resetting.running.is_some() {
        reset_all = reset_all.disabled(tr!("The settings are being reset."));
    }
    let reset_all = reset_all.show(ui);
    if reset_all.clicked() {
        screens.asked.push((all, Via::opened_by(&reset_all)));
    }
    ui.add_space(space::S);
    // While the store is not open for writing, the settings last for this session: say so
    // once, and why.
    if !screens.store.keeps()
        && let Some(sentence) = stored::session_sentence(screens.store.state(), screens.platform)
    {
        feedback::banner(ui, Status::Info, &sentence, None);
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
                } else if section == Section::Data {
                    data::show(ui, screens);
                } else if section == Section::Privacy {
                    super::privacy::show(ui, &section.summary());
                } else if settings.is_empty() {
                    ui.label(
                        Type::Body
                            .wrapped(section.summary())
                            .color(DESCRIPTION.color(&palette)),
                    );
                } else {
                    for setting in settings {
                        ui.add_space(space::S);
                        if let Some(why) = setting.why_not_here(screens.platform) {
                            feedback::banner(ui, Status::Info, &why, None);
                        } else {
                            row(ui, screens, setting);
                        }
                    }
                    ui.add_space(space::M);
                    let action = Action::ResetSettings(Some(section));
                    let mut reset = Button::quiet(action.title()).icon(Icon::Undo);
                    if section
                        .settings()
                        .iter()
                        .all(|setting| setting.is_default(&screens.preferences))
                    {
                        reset = reset.disabled(tr!("Every setting here is already its default"));
                    }
                    let reset = reset.show(ui);
                    if reset.clicked() {
                        screens.asked.push((action, Via::opened_by(&reset)));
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
    // The row's own id, so that two rows with the same control never share one.
    ui.push_id(setting, |ui| {
        row_contents(ui, screens, setting, &mut preferences, &palette)
    });
    screens.set_preferences(preferences);
}

fn row_contents(
    ui: &mut Ui,
    screens: &mut Screens,
    setting: Setting,
    preferences: &mut Preferences,
    palette: &Palette,
) {
    let palette = *palette;
    ui.label(
        Type::Body
            .wrapped(setting.label())
            .family(fonts::bold())
            .color(LABEL.color(&palette)),
    );
    ui.label(
        Type::Small
            .wrapped(setting.description())
            .color(DESCRIPTION.color(&palette)),
    );
    if setting == Setting::Motion && screens.system.motion.is_none() {
        // The host has never read the system's setting (a system whose setting it does not read
        // yet, a browser without media queries, or calls that failed): say what following it
        // means then. Where the setting is read, or not read yet, there is nothing to say.
        feedback::banner(
            ui,
            Status::Info,
            &tr!(
                "FireCraft could not read your system's reduced-motion setting, so “Follow the \
                 system” means full motion."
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
        Setting::TimeZone => {
            let choices = TIME_ZONES;
            let names = choices.map(time_zone_name).to_vec();
            let mut index = choices
                .iter()
                .position(|choice| *choice == preferences.time_zone)
                .unwrap_or_default();
            let _ = segmented(ui, &setting.label(), &mut index, &names, None);
            if let Some(choice) = choices.get(index) {
                preferences.time_zone = *choice;
            }
            // What "Your system's time zone" comes to now (ARC-072).
            let reported = screens.system_time.offset_minutes(screens.clock.now_utc());
            let said = match reported {
                Some(offset) => tr!(
                    "Your system reports the time zone {zone} now.",
                    zone = crate::dates::zone(Some(offset))
                ),
                None => {
                    tr!("This system does not report its time zone, so times are shown in UTC.")
                }
            };
            ui.label(Type::Small.wrapped(said).color(DESCRIPTION.color(&palette)));
        }
        Setting::Clock => {
            let choices = CLOCKS;
            let names = choices.map(clock_name).to_vec();
            let mut index = choices
                .iter()
                .position(|choice| *choice == preferences.clock)
                .unwrap_or_default();
            let _ = segmented(ui, &setting.label(), &mut index, &names, None);
            if let Some(choice) = choices.get(index) {
                preferences.clock = *choice;
            }
        }
        Setting::FindEmulators => {
            let _ = switch(
                ui,
                &mut preferences.find_emulators_at_start,
                &setting.label(),
                None,
            );
        }
        Setting::HubPort => {
            port_control(ui, screens, setting, &mut preferences.emulator_hub_port);
        }
        Setting::UiPort => {
            port_control(ui, screens, setting, &mut preferences.emulator_ui_port);
        }
        Setting::Scale => scale_control(ui, preferences),
    }
    if let Some(error) = screens.store.refusal(setting) {
        // The engine refused the change: the row shows what is saved, and says why.
        feedback::banner(
            ui,
            Status::Warning,
            &tr!(
                "Your change was not saved: {reason} The saved value is shown again.",
                reason = stored::refusal_reason(error, screens.store.state())
            ),
            None,
        );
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
        if setting.is_default(preferences) {
            reset = reset.disabled(tr!("It is already the default"));
        }
        if reset.show(ui).clicked() {
            setting.reset(preferences);
            screens.drafts.retain(|(draft, _)| *draft != setting);
        }
    });
}

/// A port: a number field, applied when the field is left or Enter is pressed, and only when
/// it holds a port discovery can use. What the user typed stays in the field, with what is
/// wrong with it, until it is one.
fn port_control(ui: &mut Ui, screens: &mut Screens, setting: Setting, port: &mut u16) {
    let draft = screens
        .drafts
        .iter()
        .find(|(draft, _)| *draft == setting)
        .map(|(_, text)| text.clone());
    let mut text = draft.clone().unwrap_or_else(|| port.to_string());
    let error = draft
        .as_ref()
        .filter(|text| parse_port(text).is_none())
        .map(|_| tr!("Enter a port from 1 to 65535."));
    let response = TextField::number(setting.label(), &mut text)
        .error(error)
        .show(ui);
    if response.changed() {
        screens.drafts.retain(|(draft, _)| *draft != setting);
        screens.drafts.push((setting, text.clone()));
    }
    if response.lost_focus()
        && let Some(value) = parse_port(&text)
    {
        *port = value;
        screens.drafts.retain(|(draft, _)| *draft != setting);
    }
}

/// A port discovery can use: from 1 to 65535.
fn parse_port(text: &str) -> Option<u16> {
    text.trim().parse::<u16>().ok().filter(|port| *port != 0)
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
