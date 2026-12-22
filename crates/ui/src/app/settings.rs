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
use firecraft_engine::{CONFIRMATION_REQUIRED, Invocation};
use firecraft_i18n::tr;

use firecraft_ui_core::app::confirming::Question;

use super::action::Action;
use super::preferences::Preferences;
use super::screens::Screens;
use super::shell::Via;
use super::{about, data, stored, view};
use crate::appearance::Appearance;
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

pub use firecraft_ui_core::app::settings::{Section, Setting};
use firecraft_ui_core::app::settings::{motion_unread, percent, time_zone_now, visible};

/// The settings this screen has a control for. The others are in the interface that takes this
/// one's place.
pub const SHOWN: [Setting; 9] = [
    Setting::Theme,
    Setting::Density,
    Setting::Scale,
    Setting::Motion,
    Setting::TimeZone,
    Setting::Clock,
    Setting::FindEmulators,
    Setting::HubPort,
    Setting::UiPort,
];

/// What a section without settings says, or what About is about, for the search.
fn summary(section: Section) -> String {
    match section {
        Section::Safety => tr!("There are no safety settings in this version yet."),
        other => other.summary(),
    }
}

/// The settings of `section` that this screen shows.
fn settings_of(section: Section) -> Vec<Setting> {
    let has = |setting: &Setting| SHOWN.contains(setting);
    section.settings().iter().copied().filter(has).collect()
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
        Some(section) => settings_of(section),
        None => SHOWN.to_vec(),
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
    let statement = screens.store.reset_statement(section.map(Section::kept_as));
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
                    // Behavior alone is kept as two, and the second is not on this screen.
                    section: section.and_then(|section| section.kept_as().first().copied()),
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
        let Some(settings) = visible(section, &summary(section), &settings_of(section), &query)
        else {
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
                    super::privacy::show(ui, &summary(section));
                } else if settings.is_empty() {
                    ui.label(
                        Type::Body
                            .wrapped(summary(section))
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
                    if settings_of(section)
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
        feedback::banner(ui, Status::Info, &motion_unread(), None);
    }
    match setting {
        Setting::Theme
        | Setting::Density
        | Setting::Motion
        | Setting::TimeZone
        | Setting::Clock
        | Setting::SwitcherGrouping => {
            let mut index = setting.chosen(preferences).unwrap_or_default();
            let _ = segmented(
                ui,
                &setting.label(),
                &mut index,
                &setting.choice_names(),
                None,
            );
            setting.choose(preferences, index);
            if setting == Setting::TimeZone {
                // What "Your system's time zone" comes to now (ARC-072).
                let reported = screens.system_time.offset_minutes(screens.clock.now_utc());
                let said = time_zone_now(reported);
                ui.label(Type::Small.wrapped(said).color(DESCRIPTION.color(&palette)));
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
        Setting::Scale => scale_control(ui, preferences),
        _ => number_control(ui, screens, setting, preferences),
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

/// A number field, applied when the field is left or Enter is pressed, and only when it holds a
/// number the setting takes. What the user typed stays in the field, with what is wrong with it,
/// until it is one.
fn number_control(
    ui: &mut Ui,
    screens: &mut Screens,
    setting: Setting,
    preferences: &mut Preferences,
) {
    let draft = screens
        .drafts
        .iter()
        .find(|(draft, _)| *draft == setting)
        .map(|(_, text)| text.clone());
    let mut text = draft
        .clone()
        .unwrap_or_else(|| setting.value_text(preferences));
    let error = draft
        .as_ref()
        .and_then(|text| setting.read_number(text).err());
    let response = TextField::number(setting.label(), &mut text)
        .error(error)
        .show(ui);
    if response.changed() {
        screens.drafts.retain(|(draft, _)| *draft != setting);
        screens.drafts.push((setting, text.clone()));
    }
    if response.lost_focus()
        && let Ok(value) = setting.read_number(&text)
    {
        setting.set_number(preferences, value);
        screens.drafts.retain(|(draft, _)| *draft != setting);
    }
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
