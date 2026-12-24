//! The settings as the interface shows them (UX-164): their sections, what each one is called
//! and says, its value in words, and what a search finds.
//!
//! The settings of how much the saved data, the activity log and what Undo needs may take, and for
//! how long, are not here yet.

use std::ops::RangeInclusive;

use firecraft_engine::settings::{self, ClockFormat, SwitcherGrouping, TimeZone};
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;

use super::capability;
use super::preferences::{MotionChoice, Preferences};
use crate::appearance::{Appearance, Density, ThemeChoice};
use crate::data_views::previews::PreviewMode;
use crate::tokens;
use crate::tokens::settings as numbers;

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

    /// What the section is about, for the search and under its title.
    #[must_use]
    pub fn summary(self) -> String {
        match self {
            Self::Appearance | Self::Behavior => String::new(),
            Self::Safety => tr!("What FireCraft asks about before it goes on."),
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

    /// The section `setting` is in.
    #[must_use]
    pub fn of(setting: Setting) -> Self {
        Self::ALL
            .into_iter()
            .find(|section| section.settings().contains(&setting))
            .unwrap_or(Self::Behavior)
    }

    /// Its settings, in order.
    #[must_use]
    pub const fn settings(self) -> &'static [Setting] {
        match self {
            Self::Appearance => &[
                Setting::Theme,
                Setting::Density,
                Setting::Scale,
                Setting::Motion,
                Setting::TimeZone,
                Setting::Clock,
                Setting::RecordPreview,
            ],
            Self::Behavior => &[
                Setting::FindEmulators,
                Setting::HubPort,
                Setting::UiPort,
                Setting::PageSize,
                Setting::RetryAttempts,
                Setting::SwitcherGrouping,
            ],
            Self::Safety => &[Setting::LargeRead, Setting::ProductionConfirm],
            Self::Data => &[
                Setting::QueryHistoryDays,
                Setting::QueryHistoryItems,
                Setting::KnownNamesDays,
                Setting::UsageHistoryDays,
                Setting::Capture,
            ],
            Self::Privacy | Self::About => &[],
        }
    }

    /// The engine's sections of the same settings (LOC-051).
    #[must_use]
    pub const fn kept_as(self) -> &'static [settings::Section] {
        match self {
            Self::Appearance => &[settings::Section::Appearance],
            Self::Behavior => &[settings::Section::Behavior, settings::Section::Interface],
            Self::Safety => &[settings::Section::Safety],
            Self::Data => &[settings::Section::Data],
            Self::Privacy | Self::About => &[],
        }
    }
}

/// The settings of the interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Setting {
    Theme,
    Density,
    Scale,
    Motion,
    TimeZone,
    Clock,
    /// What a closed document of the tree shows on its line (UX-209).
    RecordPreview,
    FindEmulators,
    HubPort,
    UiPort,
    PageSize,
    RetryAttempts,
    SwitcherGrouping,
    LargeRead,
    ProductionConfirm,
    QueryHistoryDays,
    QueryHistoryItems,
    KnownNamesDays,
    UsageHistoryDays,
    /// Whether what a change replaces is kept for Undo (JOB-136).
    Capture,
}

impl Setting {
    /// Every setting, in the order of the sections.
    pub const ALL: [Self; 20] = [
        Self::Theme,
        Self::Density,
        Self::Scale,
        Self::Motion,
        Self::TimeZone,
        Self::Clock,
        Self::RecordPreview,
        Self::FindEmulators,
        Self::HubPort,
        Self::UiPort,
        Self::PageSize,
        Self::RetryAttempts,
        Self::SwitcherGrouping,
        Self::LargeRead,
        Self::ProductionConfirm,
        Self::QueryHistoryDays,
        Self::QueryHistoryItems,
        Self::KnownNamesDays,
        Self::UsageHistoryDays,
        Self::Capture,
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
            Self::RecordPreview => tr!("Preview of a document"),
            Self::FindEmulators => tr!("Find emulators at start"),
            Self::HubPort => tr!("Emulator Hub port"),
            Self::UiPort => tr!("Emulator UI port"),
            Self::PageSize => tr!("Documents on a page"),
            Self::RetryAttempts => tr!("Attempts of a request"),
            Self::SwitcherGrouping => tr!("Projects in the switcher"),
            Self::LargeRead => tr!("Documents a read may reach before FireCraft asks"),
            Self::QueryHistoryDays => tr!("Days the query history is kept"),
            Self::QueryHistoryItems => tr!("Queries kept in the history"),
            Self::KnownNamesDays => tr!("Days the names seen are kept"),
            Self::UsageHistoryDays => tr!("Days the usage history is kept"),
            Self::ProductionConfirm => {
                tr!("Documents a change on Production may write before it asks")
            }
            Self::Capture => tr!("Keep what a change replaces, for Undo"),
        }
    }

    /// Whether the setting exists on `platform`: the web app never looks for emulators at
    /// start (CON-117).
    #[must_use]
    pub const fn applies(self, platform: PlatformKind) -> bool {
        !matches!((self, platform), (Self::FindEmulators, PlatformKind::Web))
    }

    /// Whether the engine reads the setting from the saved data when it acts, so that a change
    /// that is not saved changes nothing. The others are the interface's own.
    #[must_use]
    pub const fn acts_once_saved(self) -> bool {
        match self {
            Self::Theme
            | Self::Density
            | Self::Scale
            | Self::Motion
            | Self::TimeZone
            | Self::Clock
            | Self::RecordPreview
            | Self::SwitcherGrouping => false,
            Self::FindEmulators
            | Self::HubPort
            | Self::UiPort
            | Self::PageSize
            | Self::RetryAttempts
            | Self::LargeRead
            | Self::QueryHistoryDays
            | Self::QueryHistoryItems
            | Self::KnownNamesDays
            | Self::UsageHistoryDays
            | Self::ProductionConfirm
            | Self::Capture => true,
        }
    }

    /// Why the setting is not on `platform`, in the words of the other sentences that say a
    /// feature is missing here and why (PRD-003); `None` where it is. Settings shows it in the
    /// setting's place.
    #[must_use]
    pub fn why_not_here(self, platform: PlatformKind) -> Option<String> {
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

    #[must_use]
    pub fn description(self) -> String {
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
            Self::RecordPreview => tr!(
                "What a closed document shows on its line in a tree. A choice for a collection \
                 path goes before it."
            ),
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
            Self::PageSize => tr!(
                "How many documents a collection or a query reads at once. Each one is billed as \
                 a read."
            ),
            Self::RetryAttempts => tr!(
                "How often a request is sent in all when Google is busy or the network fails. 1 \
                 means that it is not sent again."
            ),
            Self::SwitcherGrouping => tr!(
                "Whether the switcher lists your projects in your groups, or under the account \
                 or key they use."
            ),
            Self::LargeRead => tr!(
                "Once a view would bring its total above this many documents, FireCraft asks \
                 before it reads on."
            ),
            Self::ProductionConfirm => tr!(
                "On a connection marked Production, FireCraft asks before a change writes more \
                 documents than this, and says how many. Before it deletes, it always asks."
            ),
            Self::Capture => tr!(
                "What a change replaces or deletes is kept on this device, encrypted, until its \
                 entry in the activity log expires, so that the change can be undone."
            ),
            Self::QueryHistoryDays => {
                tr!("A query you ran is forgotten once it is older than this.")
            }
            Self::QueryHistoryItems => {
                tr!("Of each database, only this many of the latest queries are remembered.")
            }
            Self::KnownNamesDays => tr!(
                "The names of collections you browsed are remembered, to go back to them, until \
                 they were not seen for this long."
            ),
            Self::UsageHistoryDays => tr!(
                "The counts of the documents read, written and deleted are kept by day for this \
                 long."
            ),
        }
    }

    #[must_use]
    pub fn reset_label(self) -> String {
        match self {
            Self::Theme => tr!("Reset theme"),
            Self::Density => tr!("Reset density"),
            Self::Scale => tr!("Reset interface scale"),
            Self::Motion => tr!("Reset motion"),
            Self::TimeZone => tr!("Reset time zone"),
            Self::Clock => tr!("Reset clock"),
            Self::RecordPreview => tr!("Reset preview of a document"),
            Self::FindEmulators => tr!("Reset finding emulators at start"),
            Self::HubPort => tr!("Reset Emulator Hub port"),
            Self::UiPort => tr!("Reset Emulator UI port"),
            Self::PageSize => tr!("Reset documents on a page"),
            Self::RetryAttempts => tr!("Reset attempts of a request"),
            Self::SwitcherGrouping => tr!("Reset projects in the switcher"),
            Self::LargeRead => tr!("Reset when FireCraft asks before a read"),
            Self::ProductionConfirm => tr!("Reset when a change on Production asks"),
            Self::Capture => tr!("Reset keeping what a change replaces"),
            Self::QueryHistoryDays => tr!("Reset days the query history is kept"),
            Self::QueryHistoryItems => tr!("Reset queries kept in the history"),
            Self::KnownNamesDays => tr!("Reset days the names seen are kept"),
            Self::UsageHistoryDays => tr!("Reset days the usage history is kept"),
        }
    }

    /// The numbers the setting takes, when it is one.
    #[must_use]
    pub const fn numbers(self) -> Option<RangeInclusive<u32>> {
        Some(match self {
            Self::HubPort | Self::UiPort => numbers::PORTS,
            Self::PageSize => firecraft_engine::firestore::PAGE_SIZES,
            Self::RetryAttempts => numbers::ATTEMPTS,
            Self::LargeRead => firecraft_engine::firestore::queries::LARGE_READ_ITEMS,
            Self::ProductionConfirm => firecraft_engine::safety::PRODUCTION_CONFIRM_ITEMS,
            Self::QueryHistoryDays | Self::KnownNamesDays | Self::UsageHistoryDays => {
                numbers::KEPT_DAYS
            }
            Self::QueryHistoryItems => numbers::KEPT_QUERIES,
            _ => return None,
        })
    }

    /// Its number in `preferences`, when it is one.
    #[must_use]
    pub const fn number(self, preferences: &Preferences) -> Option<u32> {
        Some(match self {
            Self::HubPort => preferences.emulator_hub_port as u32,
            Self::UiPort => preferences.emulator_ui_port as u32,
            Self::PageSize => preferences.page_size,
            Self::RetryAttempts => preferences.retry_attempts,
            Self::LargeRead => preferences.large_read,
            Self::ProductionConfirm => preferences.production_confirm,
            Self::QueryHistoryDays => preferences.query_history_days,
            Self::QueryHistoryItems => preferences.query_history_items,
            Self::KnownNamesDays => preferences.known_names_days,
            Self::UsageHistoryDays => preferences.usage_history_days,
            _ => return None,
        })
    }

    /// Changes its number in `preferences`; a setting that is no number, or a number it does not
    /// take, changes nothing.
    pub fn set_number(self, preferences: &mut Preferences, number: u32) {
        if self
            .numbers()
            .is_none_or(|numbers| !numbers.contains(&number))
        {
            return;
        }
        let port = u16::try_from(number).ok();
        match self {
            Self::HubPort => {
                preferences.emulator_hub_port = port.unwrap_or(preferences.emulator_hub_port);
            }
            Self::UiPort => {
                preferences.emulator_ui_port = port.unwrap_or(preferences.emulator_ui_port);
            }
            Self::PageSize => preferences.page_size = number,
            Self::RetryAttempts => preferences.retry_attempts = number,
            Self::LargeRead => preferences.large_read = number,
            Self::ProductionConfirm => preferences.production_confirm = number,
            Self::QueryHistoryDays => preferences.query_history_days = number,
            Self::QueryHistoryItems => preferences.query_history_items = number,
            Self::KnownNamesDays => preferences.known_names_days = number,
            Self::UsageHistoryDays => preferences.usage_history_days = number,
            _ => {}
        }
    }

    /// Whether it is on in `preferences`, when it is one that is on or off.
    #[must_use]
    pub const fn is_on(self, preferences: &Preferences) -> Option<bool> {
        match self {
            Self::FindEmulators => Some(preferences.find_emulators_at_start),
            Self::Capture => Some(preferences.capture),
            _ => None,
        }
    }

    /// Turns it on or off in `preferences`; one that is neither stays as it is.
    pub const fn turn(self, preferences: &mut Preferences, on: bool) {
        match self {
            Self::FindEmulators => preferences.find_emulators_at_start = on,
            Self::Capture => preferences.capture = on,
            _ => {}
        }
    }

    /// The number typed as `text`, or what is wrong with it.
    ///
    /// # Errors
    ///
    /// The sentence to show under the field.
    pub fn read_number(self, text: &str) -> Result<u32, String> {
        let Some(numbers) = self.numbers() else {
            return Err(String::new());
        };
        if let Ok(number) = text.trim().parse::<u32>()
            && numbers.contains(&number)
        {
            return Ok(number);
        }
        Err(if matches!(self, Self::HubPort | Self::UiPort) {
            tr!("Enter a port from 1 to 65535.")
        } else {
            tr!(
                "Enter a whole number from {least} to {most}.",
                least = numbers.start(),
                most = numbers.end()
            )
        })
    }

    /// The setting's value in `preferences`, in words.
    #[must_use]
    pub fn value_text(self, preferences: &Preferences) -> String {
        match self {
            Self::Theme => theme_name(preferences.theme),
            Self::Density => density_name(preferences.density),
            Self::Scale => percent(preferences.scale),
            Self::Motion => motion_name(preferences.motion),
            Self::TimeZone => time_zone_name(preferences.time_zone),
            Self::Clock => clock_name(preferences.clock),
            Self::RecordPreview => preferences.record_preview.mode().name(),
            Self::FindEmulators | Self::Capture => {
                self.is_on(preferences).map(on_off).unwrap_or_default()
            }
            Self::SwitcherGrouping => grouping_name(preferences.switcher_grouping),
            number => number
                .number(preferences)
                .map(|number| number.to_string())
                .unwrap_or_default(),
        }
    }

    #[must_use]
    pub fn is_default(self, preferences: &Preferences) -> bool {
        let default = Preferences::default();
        match self {
            Self::Theme => preferences.theme == default.theme,
            Self::Density => preferences.density == default.density,
            Self::Scale => {
                (scale_of(preferences) - scale_of(&default)).abs()
                    < tokens::scale::STEP * tokens::shape::HALF
            }
            Self::Motion => preferences.motion == default.motion,
            Self::TimeZone => preferences.time_zone == default.time_zone,
            Self::Clock => preferences.clock == default.clock,
            Self::RecordPreview => preferences.record_preview == default.record_preview,
            Self::FindEmulators | Self::Capture => self.is_on(preferences) == self.is_on(&default),
            Self::SwitcherGrouping => preferences.switcher_grouping == default.switcher_grouping,
            number => number.number(preferences) == number.number(&default),
        }
    }

    pub fn reset(self, preferences: &mut Preferences) {
        let default = Preferences::default();
        match self {
            Self::Theme => preferences.theme = default.theme,
            Self::Density => preferences.density = default.density,
            Self::Scale => preferences.scale = default.scale,
            Self::Motion => preferences.motion = default.motion,
            Self::TimeZone => preferences.time_zone = default.time_zone,
            Self::Clock => preferences.clock = default.clock,
            Self::RecordPreview => preferences.record_preview = default.record_preview,
            Self::FindEmulators | Self::Capture => {
                if let Some(on) = self.is_on(&default) {
                    self.turn(preferences, on);
                }
            }
            Self::SwitcherGrouping => preferences.switcher_grouping = default.switcher_grouping,
            number => {
                if let Some(value) = number.number(&default) {
                    number.set_number(preferences, value);
                }
            }
        }
    }

    /// The names of the setting's choices, as its control shows them.
    #[must_use]
    pub fn choice_names(self) -> Vec<String> {
        match self {
            Self::Theme => THEMES.map(theme_name).to_vec(),
            Self::Density => DENSITIES.map(density_name).to_vec(),
            Self::Motion => MOTIONS.map(motion_name).to_vec(),
            Self::TimeZone => TIME_ZONES.map(time_zone_name).to_vec(),
            Self::Clock => CLOCKS.map(clock_name).to_vec(),
            Self::RecordPreview => PreviewMode::ALL.map(PreviewMode::name).to_vec(),
            Self::SwitcherGrouping => GROUPINGS.map(grouping_name).to_vec(),
            Self::FindEmulators | Self::Capture => vec![on_off(true), on_off(false)],
            Self::Scale => vec![
                tr!("Smaller interface"),
                tr!("Larger interface"),
                percent(tokens::scale::MIN),
                percent(tokens::scale::DEFAULT),
                percent(tokens::scale::MAX),
            ],
            _ => Vec::new(),
        }
    }

    /// The place among [`Setting::choice_names`] of the choice in `preferences`, for a setting
    /// chosen from a list.
    #[must_use]
    pub fn chosen(self, preferences: &Preferences) -> Option<usize> {
        let place = |found: Option<usize>| found.or(Some(usize::MAX));
        match self {
            Self::Theme => place(THEMES.iter().position(|one| *one == preferences.theme)),
            Self::Density => place(DENSITIES.iter().position(|one| *one == preferences.density)),
            Self::Motion => place(MOTIONS.iter().position(|one| *one == preferences.motion)),
            Self::TimeZone => place(
                TIME_ZONES
                    .iter()
                    .position(|one| *one == preferences.time_zone),
            ),
            Self::Clock => place(CLOCKS.iter().position(|one| *one == preferences.clock)),
            Self::SwitcherGrouping => place(
                GROUPINGS
                    .iter()
                    .position(|one| *one == preferences.switcher_grouping),
            ),
            _ => None,
        }
    }

    /// Chooses the choice at `place` of [`Setting::choice_names`].
    pub fn choose(self, preferences: &mut Preferences, place: usize) {
        match self {
            Self::Theme => {
                preferences.theme = THEMES.get(place).copied().unwrap_or(preferences.theme);
            }
            Self::Density => {
                preferences.density = DENSITIES.get(place).copied().unwrap_or(preferences.density);
            }
            Self::Motion => {
                preferences.motion = MOTIONS.get(place).copied().unwrap_or(preferences.motion);
            }
            Self::TimeZone => {
                preferences.time_zone = TIME_ZONES
                    .get(place)
                    .copied()
                    .unwrap_or(preferences.time_zone);
            }
            Self::Clock => {
                preferences.clock = CLOCKS.get(place).copied().unwrap_or(preferences.clock);
            }
            Self::SwitcherGrouping => {
                preferences.switcher_grouping = GROUPINGS
                    .get(place)
                    .copied()
                    .unwrap_or(preferences.switcher_grouping);
            }
            _ => {}
        }
    }

    /// Whether the search `query` (in lower case) finds this setting: in its name, its
    /// description, its default or the name of any of its choices, whatever their case. A
    /// section's title is matched by [`visible`].
    #[must_use]
    pub fn matches(self, query: &str) -> bool {
        let default = Preferences::default();
        [self.label(), self.description(), self.value_text(&default)]
            .into_iter()
            .chain(self.choice_names())
            .any(|text| text.to_lowercase().contains(query))
    }
}

/// The choices of each setting with a fixed set of them, in the order their control shows them.
pub const THEMES: [ThemeChoice; 3] = [ThemeChoice::Light, ThemeChoice::Dark, ThemeChoice::System];
pub const DENSITIES: [Density; 2] = [Density::Comfortable, Density::Compact];
pub const MOTIONS: [MotionChoice; 3] = [
    MotionChoice::System,
    MotionChoice::Full,
    MotionChoice::Reduced,
];
pub const TIME_ZONES: [TimeZone; 2] = [TimeZone::System, TimeZone::Utc];
pub const CLOCKS: [ClockFormat; 3] = [
    ClockFormat::System,
    ClockFormat::TwelveHour,
    ClockFormat::TwentyFourHour,
];
pub const GROUPINGS: [SwitcherGrouping; 2] =
    [SwitcherGrouping::Groups, SwitcherGrouping::Credential];

fn scale_of(preferences: &Preferences) -> f32 {
    Appearance {
        scale: preferences.scale,
        ..Appearance::default()
    }
    .clamped_scale()
}

#[must_use]
pub fn percent(scale: f32) -> String {
    let scale = Appearance {
        scale,
        ..Appearance::default()
    }
    .clamped_scale();
    tr!("{percent}%", percent = (scale * tokens::PERCENT).round())
}

#[must_use]
pub fn theme_name(theme: ThemeChoice) -> String {
    match theme {
        ThemeChoice::Light => tr!("Light"),
        ThemeChoice::Dark => tr!("Dark"),
        ThemeChoice::System => tr!(context: "theme", "System"),
    }
}

#[must_use]
pub fn density_name(density: Density) -> String {
    match density {
        Density::Comfortable => tr!("Comfortable"),
        Density::Compact => tr!("Compact"),
    }
}

#[must_use]
pub fn motion_name(motion: MotionChoice) -> String {
    match motion {
        MotionChoice::System => tr!("Follow the system"),
        MotionChoice::Full => tr!("Full"),
        MotionChoice::Reduced => tr!("Reduced"),
    }
}

#[must_use]
pub fn time_zone_name(time_zone: TimeZone) -> String {
    match time_zone {
        TimeZone::System => tr!("Your system's time zone"),
        TimeZone::Utc => tr!("UTC"),
    }
}

#[must_use]
pub fn clock_name(clock: ClockFormat) -> String {
    match clock {
        ClockFormat::System => tr!(context: "clock", "As your system shows it"),
        ClockFormat::TwelveHour => tr!("12-hour"),
        ClockFormat::TwentyFourHour => tr!("24-hour"),
    }
}

#[must_use]
pub fn grouping_name(grouping: SwitcherGrouping) -> String {
    match grouping {
        SwitcherGrouping::Groups => tr!("In your groups"),
        SwitcherGrouping::Credential => tr!("By credential"),
    }
}

#[must_use]
pub fn on_off(on: bool) -> String {
    if on { tr!("On") } else { tr!("Off") }
}

/// What following the system means where its reduced-motion setting was never read (UX-125).
#[must_use]
pub fn motion_unread() -> String {
    tr!(
        "FireCraft could not read your system's reduced-motion setting, so “Follow the system” \
         means full motion."
    )
}

/// What "Your system's time zone" comes to now, given the offset the system reports, in minutes
/// (ARC-072).
#[must_use]
pub fn time_zone_now(reported: Option<i32>) -> String {
    match reported {
        Some(offset) => tr!(
            "Your system reports the time zone {zone} now.",
            zone = crate::dates::zone(Some(offset))
        ),
        None => tr!("This system does not report its time zone, so times are shown in UTC."),
    }
}

/// What the search `query` (in lower case) shows of a section with `summary` and `settings`: all
/// of it, some settings, or nothing. A setting that is not on this platform is in it too: its
/// place says why (PRD-003).
#[must_use]
pub fn visible(
    section: Section,
    summary: &str,
    settings: &[Setting],
    query: &str,
) -> Option<Vec<Setting>> {
    if query.is_empty()
        || section.title().to_lowercase().contains(query)
        || summary.to_lowercase().contains(query)
    {
        return Some(settings.to_vec());
    }
    let found: Vec<Setting> = settings
        .iter()
        .copied()
        .filter(|setting| setting.matches(query))
        .collect();
    (!found.is_empty()).then_some(found)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    reason = "a test reports a failed unwrap as its failure"
)]
mod tests {
    use firecraft_engine::settings::{Settings, TABLE};
    use firecraft_testkit::covers;

    use super::*;
    use crate::app::kept::{key_of, setting_of};

    /// A setting the engine has and the interface shows nowhere is one of these: a limit of what is
    /// kept of the changes of documents, or one that is changed by its own act.
    const WITHOUT_EFFECT: [&str; 6] = [
        "behavior.first_run_completed",
        "retention.activity_days",
        "retention.activity_mib",
        "undo.capture_items",
        "undo.capture_mib",
        "store.size_limit_mib",
    ];

    /// The least and the most a field takes are what the engine takes, and each setting is in the
    /// section that resets it.
    #[test]
    fn every_setting_acted_on_is_in_settings_with_its_key_and_its_range() {
        covers!("LOC-044", "ARC-052");
        for row in TABLE {
            let Some(setting) = setting_of(row.key) else {
                assert!(
                    WITHOUT_EFFECT.contains(&row.key),
                    "{} is not shown",
                    row.key
                );
                continue;
            };
            let sections: Vec<Section> = Section::ALL
                .into_iter()
                .filter(|section| section.settings().contains(&setting))
                .collect();
            assert_eq!(sections.len(), 1, "{}", row.key);
            assert!(sections[0].kept_as().contains(&row.section), "{}", row.key);
        }
        for setting in Setting::ALL {
            assert_eq!(setting_of(key_of(setting).unwrap()), Some(setting));
        }
        for setting in Setting::ALL {
            let Some(numbers) = setting.numbers() else {
                continue;
            };
            let key = key_of(setting).unwrap();
            let (least, most) = (*numbers.start(), *numbers.end());
            for (number, taken) in [
                (least, true),
                (most, true),
                (least.saturating_sub(1), false),
                (most.saturating_add(1), false),
            ] {
                let mut engine = Settings::default();
                assert_eq!(
                    engine.set(key, &number.into()).is_ok(),
                    taken,
                    "{key} {number}"
                );
                assert_eq!(setting.read_number(&format!(" {number} ")).is_ok(), taken);
                let mut preferences = Preferences::default();
                setting.set_number(&mut preferences, number);
                let set = setting.number(&preferences) == Some(number);
                assert_eq!(set, taken, "{key} {number}");
                if taken {
                    let kept = preferences.to_settings(&Settings::default());
                    assert_eq!(kept.get(key).unwrap(), number);
                    assert_eq!(Preferences::from_settings(&kept), preferences);
                    setting.reset(&mut preferences);
                    assert!(setting.is_default(&preferences));
                }
            }
            for wrong in ["", "x", "1.5", "-1"] {
                assert!(setting.read_number(wrong).is_err());
            }
        }
    }

    #[test]
    fn a_time_zone_a_clock_and_every_other_choice_is_what_its_control_shows() {
        covers!("ARC-072");
        for setting in Setting::ALL {
            let names = setting.choice_names();
            if setting.chosen(&Preferences::default()).is_none() {
                continue;
            }
            for (place, name) in names.iter().enumerate() {
                let mut preferences = Preferences::default();
                setting.choose(&mut preferences, place);
                assert_eq!(setting.chosen(&preferences), Some(place));
                assert_eq!(&setting.value_text(&preferences), name);
            }
        }
    }
}
