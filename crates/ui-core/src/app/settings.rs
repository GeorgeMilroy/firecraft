//! The settings as the interface shows them (UX-164): their sections, what each one is called
//! and says, its value in words, and what a search finds.

use std::ops::RangeInclusive;

use firecraft_engine::settings::display::{
    DataFont, DataTextSize, DigitGrouping, FractionDigits, GeopointFormat, ID_LENGTHS,
    MAX_LABEL_CHARS, MAX_PATTERN_CHARS, TimestampFormat, is_plain_text,
};
use firecraft_engine::settings::{self, ClockFormat, SwitcherGrouping, TimeZone, ToastPosition};
use firecraft_i18n::tr;
use firecraft_ports::PlatformKind;

use super::capability;
use super::preferences::{MotionChoice, Preferences};
use crate::appearance::{Appearance, Density, ThemeChoice};
use crate::data_views::previews::PreviewMode;
use crate::tokens;
use crate::tokens::data::FRACTION_DIGITS;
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
                Setting::DataFont,
                Setting::DataTextSize,
                Setting::GridLines,
                Setting::FixedColumnWidth,
                Setting::ColumnWidth,
                Setting::InlinePreviews,
                Setting::TimestampFormat,
                Setting::TimestampPattern,
                Setting::NumberGrouping,
                Setting::FractionDigits,
                Setting::GeopointFormat,
                Setting::IdLength,
                Setting::StringQuotes,
                Setting::EmptyStringLabel,
                Setting::DigitGrouping,
            ],
            Self::Behavior => &[
                Setting::FindEmulators,
                Setting::HubPort,
                Setting::UiPort,
                Setting::PageSize,
                Setting::ExpandRequests,
                Setting::RetryAttempts,
                Setting::SwitcherGrouping,
                Setting::ToastPosition,
                Setting::ToastSeconds,
                Setting::SuccessToasts,
                Setting::CostMeter,
            ],
            Self::Safety => &[Setting::LargeRead, Setting::ProductionConfirm],
            Self::Data => &[
                Setting::QueryHistoryDays,
                Setting::QueryHistoryItems,
                Setting::KnownNamesDays,
                Setting::UsageHistoryDays,
                Setting::ActivityDays,
                Setting::ActivityMib,
                Setting::Capture,
                Setting::CaptureItems,
                Setting::CaptureMib,
                Setting::SizeLimit,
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
    /// The face and the size of data (UX-346).
    DataFont,
    DataTextSize,
    /// The lines and the columns of tables (UX-212, UX-201).
    GridLines,
    FixedColumnWidth,
    ColumnWidth,
    /// Previews of maps and arrays on one line (UX-204).
    InlinePreviews,
    /// How values are written (UX-212).
    TimestampFormat,
    TimestampPattern,
    NumberGrouping,
    FractionDigits,
    GeopointFormat,
    IdLength,
    StringQuotes,
    EmptyStringLabel,
    /// The digits of the interface's own numbers (ARC-094).
    DigitGrouping,
    FindEmulators,
    HubPort,
    UiPort,
    PageSize,
    ExpandRequests,
    RetryAttempts,
    SwitcherGrouping,
    /// Where toasts appear, how long they stay, and whether successes are told (UX-353).
    ToastPosition,
    ToastSeconds,
    SuccessToasts,
    /// Whether the status bar shows what the session cost (PRD-055).
    CostMeter,
    LargeRead,
    ProductionConfirm,
    QueryHistoryDays,
    QueryHistoryItems,
    KnownNamesDays,
    UsageHistoryDays,
    /// How long the activity log is kept, and how large it may grow (JOB-123).
    ActivityDays,
    ActivityMib,
    /// Whether what a change replaces is kept for Undo (JOB-136).
    Capture,
    /// How much of what one change replaces is kept (JOB-130).
    CaptureItems,
    CaptureMib,
    /// The size the saved data is kept under (LOC-033).
    SizeLimit,
}

impl Setting {
    /// Every setting, in the order of the sections.
    pub const ALL: [Self; 45] = [
        Self::Theme,
        Self::Density,
        Self::Scale,
        Self::Motion,
        Self::TimeZone,
        Self::Clock,
        Self::RecordPreview,
        Self::DataFont,
        Self::DataTextSize,
        Self::GridLines,
        Self::FixedColumnWidth,
        Self::ColumnWidth,
        Self::InlinePreviews,
        Self::TimestampFormat,
        Self::TimestampPattern,
        Self::NumberGrouping,
        Self::FractionDigits,
        Self::GeopointFormat,
        Self::IdLength,
        Self::StringQuotes,
        Self::EmptyStringLabel,
        Self::DigitGrouping,
        Self::FindEmulators,
        Self::HubPort,
        Self::UiPort,
        Self::PageSize,
        Self::ExpandRequests,
        Self::RetryAttempts,
        Self::SwitcherGrouping,
        Self::ToastPosition,
        Self::ToastSeconds,
        Self::SuccessToasts,
        Self::CostMeter,
        Self::LargeRead,
        Self::ProductionConfirm,
        Self::QueryHistoryDays,
        Self::QueryHistoryItems,
        Self::KnownNamesDays,
        Self::UsageHistoryDays,
        Self::ActivityDays,
        Self::ActivityMib,
        Self::Capture,
        Self::CaptureItems,
        Self::CaptureMib,
        Self::SizeLimit,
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
            Self::DataFont => tr!("Font of data"),
            Self::DataTextSize => tr!("Text size of data"),
            Self::GridLines => tr!("Grid lines"),
            Self::FixedColumnWidth => tr!("Same width for every column"),
            Self::ColumnWidth => tr!("Column width"),
            Self::InlinePreviews => tr!("Previews of maps and arrays"),
            Self::TimestampFormat => tr!("Timestamps"),
            Self::TimestampPattern => tr!("Timestamp pattern"),
            Self::NumberGrouping => tr!("Group the digits of data"),
            Self::FractionDigits => tr!("Digits after the decimal point"),
            Self::GeopointFormat => tr!("Geopoints"),
            Self::IdLength => tr!("Length of identifiers"),
            Self::StringQuotes => tr!("Quotes around strings"),
            Self::EmptyStringLabel => tr!("Label of an empty string"),
            Self::DigitGrouping => tr!("Digits of FireCraft's own numbers"),
            Self::FindEmulators => tr!("Find emulators at start"),
            Self::HubPort => tr!("Emulator Hub port"),
            Self::UiPort => tr!("Emulator UI port"),
            Self::PageSize => tr!("Documents on a page"),
            Self::ExpandRequests => tr!("Requests of Expand all"),
            Self::RetryAttempts => tr!("Attempts of a request"),
            Self::SwitcherGrouping => tr!("Projects in the switcher"),
            Self::ToastPosition => tr!("Place of short messages"),
            Self::ToastSeconds => tr!("Seconds a short message stays"),
            Self::SuccessToasts => tr!("Say when an action succeeded"),
            Self::CostMeter => tr!("Show the count of reads and writes in the status bar"),
            Self::LargeRead => tr!("Documents a read may reach before FireCraft asks"),
            Self::QueryHistoryDays => tr!("Days the query history is kept"),
            Self::QueryHistoryItems => tr!("Queries kept in the history"),
            Self::KnownNamesDays => tr!("Days the names seen are kept"),
            Self::UsageHistoryDays => tr!("Days the usage history is kept"),
            Self::ProductionConfirm => {
                tr!("Documents a change on Production may write before it asks")
            }
            Self::Capture => tr!("Keep what a change replaces, for Undo"),
            Self::ActivityDays => tr!("Days the activity log is kept"),
            Self::ActivityMib => tr!("Size of the activity log, in MiB"),
            Self::CaptureItems => tr!("Items one change keeps for Undo"),
            Self::CaptureMib => tr!("Size one change keeps for Undo, in MiB"),
            Self::SizeLimit => tr!("Size limit of the saved data, in MiB"),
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
            | Self::DataFont
            | Self::DataTextSize
            | Self::GridLines
            | Self::FixedColumnWidth
            | Self::ColumnWidth
            | Self::InlinePreviews
            | Self::TimestampFormat
            | Self::TimestampPattern
            | Self::NumberGrouping
            | Self::FractionDigits
            | Self::GeopointFormat
            | Self::IdLength
            | Self::StringQuotes
            | Self::EmptyStringLabel
            | Self::DigitGrouping
            | Self::SwitcherGrouping
            | Self::ToastPosition
            | Self::ToastSeconds
            | Self::SuccessToasts
            | Self::CostMeter => false,
            Self::FindEmulators
            | Self::HubPort
            | Self::UiPort
            | Self::PageSize
            | Self::ExpandRequests
            | Self::RetryAttempts
            | Self::LargeRead
            | Self::QueryHistoryDays
            | Self::QueryHistoryItems
            | Self::KnownNamesDays
            | Self::UsageHistoryDays
            | Self::ProductionConfirm
            | Self::ActivityDays
            | Self::ActivityMib
            | Self::Capture
            | Self::CaptureItems
            | Self::CaptureMib
            | Self::SizeLimit => true,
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
            Self::DataFont => tr!("The font of values in tables, trees and details."),
            Self::DataTextSize => {
                tr!("How large values are, in points, on top of the interface scale.")
            }
            Self::GridLines => tr!("Lines between the rows and the columns of a table of data."),
            Self::FixedColumnWidth => tr!(
                "Without it, a column is as wide as its name and the values of the first page \
                 need. A width you dragged stays."
            ),
            Self::ColumnWidth => {
                tr!("The width in points that columns have while all are given the same.")
            }
            Self::InlinePreviews => tr!(
                "Show the first entries of a map or an array on its line. The toolbar of a \
                 collection changes it for that view."
            ),
            Self::TimestampFormat => tr!(
                "How dates and times in your data are written. What you copy or export stays \
                 exact, here and in the settings below."
            ),
            Self::TimestampPattern => tr!(
                "Used while timestamps have your own pattern: yyyy, MM, dd, HH, mm, ss, SSS, \
                 SSSSSS and XXX stand for the year, month, day, hour, minute, second, \
                 milliseconds, microseconds and offset. Text in single quotes is kept."
            ),
            Self::NumberGrouping => tr!("Show 1234567 in your data as 1,234,567."),
            Self::FractionDigits => tr!(
                "A number that has more digits is rounded on screen and marked as shown \
                 approximately."
            ),
            Self::GeopointFormat => tr!("How the places in your data are written."),
            Self::IdLength => tr!(
                "Show only this many characters of a document's ID, from 8 to 40. Leave it empty \
                 to show the whole ID."
            ),
            Self::StringQuotes => tr!("Put quotes around the strings in your data."),
            Self::EmptyStringLabel => tr!("What is shown where a string has no characters."),
            Self::DigitGrouping => tr!(
                "Whether counts and sizes that FireCraft shows are written as 1,234 or 1234. \
                 Your data has its own setting."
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
            Self::ExpandRequests => tr!(
                "Expand all in the tree loads what is below a node. When that needs more requests \
                 than this, FireCraft says how many and asks first."
            ),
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
            Self::ToastPosition => {
                tr!("Where FireCraft says what happened. In a narrow window, always the bottom.")
            }
            Self::ToastSeconds => tr!(
                "How long such a message stays when it offers nothing to do. One that offers Undo \
                 or another action stays until you dismiss it."
            ),
            Self::SuccessToasts => tr!(
                "Errors, warnings and messages that offer an action are shown whatever you choose \
                 here."
            ),
            Self::CostMeter => tr!(
                "What the session asked of Firestore is counted either way: the usage history in \
                 the menu shows it."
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
            Self::ActivityDays => tr!(
                "An entry of the activity log is deleted once it is older than this, with what \
                 was kept to undo it."
            ),
            Self::ActivityMib => tr!(
                "When the activity log, with what is kept for Undo, grows beyond this, its oldest \
                 entries are deleted."
            ),
            Self::CaptureItems => tr!(
                "A change of more items than this keeps nothing for Undo, and FireCraft says so \
                 before it."
            ),
            Self::CaptureMib => tr!(
                "A change that replaces more than this keeps nothing for Undo. It is at most half \
                 of the size limit of the saved data."
            ),
            Self::SizeLimit => tr!(
                "Near this size, FireCraft deletes what was kept to undo the oldest changes, and \
                 then the oldest entries of the activity log."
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
            Self::DataFont => tr!("Reset font of data"),
            Self::DataTextSize => tr!("Reset text size of data"),
            Self::GridLines => tr!("Reset grid lines"),
            Self::FixedColumnWidth => tr!("Reset same width for every column"),
            Self::ColumnWidth => tr!("Reset column width"),
            Self::InlinePreviews => tr!("Reset previews of maps and arrays"),
            Self::TimestampFormat => tr!("Reset timestamps"),
            Self::TimestampPattern => tr!("Reset timestamp pattern"),
            Self::NumberGrouping => tr!("Reset grouping the digits of data"),
            Self::FractionDigits => tr!("Reset digits after the decimal point"),
            Self::GeopointFormat => tr!("Reset geopoints"),
            Self::IdLength => tr!("Reset length of identifiers"),
            Self::StringQuotes => tr!("Reset quotes around strings"),
            Self::EmptyStringLabel => tr!("Reset label of an empty string"),
            Self::DigitGrouping => tr!("Reset digits of FireCraft's own numbers"),
            Self::FindEmulators => tr!("Reset finding emulators at start"),
            Self::HubPort => tr!("Reset Emulator Hub port"),
            Self::UiPort => tr!("Reset Emulator UI port"),
            Self::PageSize => tr!("Reset documents on a page"),
            Self::ExpandRequests => tr!("Reset requests of Expand all"),
            Self::RetryAttempts => tr!("Reset attempts of a request"),
            Self::SwitcherGrouping => tr!("Reset projects in the switcher"),
            Self::ToastPosition => tr!("Reset place of short messages"),
            Self::ToastSeconds => tr!("Reset seconds a short message stays"),
            Self::SuccessToasts => tr!("Reset saying when an action succeeded"),
            Self::CostMeter => tr!("Reset showing the count in the status bar"),
            Self::LargeRead => tr!("Reset when FireCraft asks before a read"),
            Self::ProductionConfirm => tr!("Reset when a change on Production asks"),
            Self::Capture => tr!("Reset keeping what a change replaces"),
            Self::QueryHistoryDays => tr!("Reset days the query history is kept"),
            Self::QueryHistoryItems => tr!("Reset queries kept in the history"),
            Self::KnownNamesDays => tr!("Reset days the names seen are kept"),
            Self::UsageHistoryDays => tr!("Reset days the usage history is kept"),
            Self::ActivityDays => tr!("Reset days the activity log is kept"),
            Self::ActivityMib => tr!("Reset size of the activity log"),
            Self::CaptureItems => tr!("Reset items one change keeps for Undo"),
            Self::CaptureMib => tr!("Reset size one change keeps for Undo"),
            Self::SizeLimit => tr!("Reset size limit of the saved data"),
        }
    }

    /// The numbers the setting takes, when it is one.
    #[must_use]
    pub const fn numbers(self) -> Option<RangeInclusive<u32>> {
        Some(match self {
            Self::HubPort | Self::UiPort => numbers::PORTS,
            Self::ColumnWidth => numbers::COLUMN_WIDTHS,
            Self::PageSize => firecraft_engine::firestore::PAGE_SIZES,
            Self::ExpandRequests => firecraft_engine::firestore::EXPAND_ALL_REQUESTS,
            Self::RetryAttempts => numbers::ATTEMPTS,
            Self::ToastSeconds => numbers::TOAST_SECONDS,
            Self::LargeRead => firecraft_engine::firestore::queries::LARGE_READ_ITEMS,
            Self::ProductionConfirm => firecraft_engine::safety::PRODUCTION_CONFIRM_ITEMS,
            Self::QueryHistoryDays
            | Self::KnownNamesDays
            | Self::UsageHistoryDays
            | Self::ActivityDays => numbers::KEPT_DAYS,
            Self::ActivityMib => numbers::ACTIVITY_MIB,
            Self::CaptureItems => numbers::CAPTURE_ITEMS,
            Self::CaptureMib => numbers::CAPTURE_MIB,
            Self::SizeLimit => numbers::SIZE_MIB,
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
            Self::ColumnWidth => preferences.display.column_width as u32,
            Self::PageSize => preferences.page_size,
            Self::ExpandRequests => preferences.expand_requests,
            Self::RetryAttempts => preferences.retry_attempts,
            Self::ToastSeconds => preferences.toast_seconds,
            Self::LargeRead => preferences.large_read,
            Self::ProductionConfirm => preferences.production_confirm,
            Self::QueryHistoryDays => preferences.query_history_days,
            Self::QueryHistoryItems => preferences.query_history_items,
            Self::KnownNamesDays => preferences.known_names_days,
            Self::UsageHistoryDays => preferences.usage_history_days,
            Self::ActivityDays => preferences.activity_days,
            Self::ActivityMib => preferences.activity_mib,
            Self::CaptureItems => preferences.capture_items,
            Self::CaptureMib => preferences.capture_mib,
            Self::SizeLimit => preferences.size_limit,
            _ => return None,
        })
    }

    /// Why `number` cannot be taken beside the other settings in `preferences`, if so: what one
    /// change keeps for Undo is at most half of the size of the saved data (LOC-044).
    #[must_use]
    pub fn why_not_beside(self, number: u32, preferences: &Preferences) -> Option<String> {
        let (capture, size) = match self {
            Self::CaptureMib => (number, preferences.size_limit),
            Self::SizeLimit => (preferences.capture_mib, number),
            _ => return None,
        };
        if capture.saturating_mul(numbers::CAPTURES) <= size {
            return None;
        }
        Some(if self == Self::SizeLimit {
            tr!(
                "Enter at least {least}, twice what one change keeps for Undo, or lower that first.",
                least = capture.saturating_mul(numbers::CAPTURES)
            )
        } else {
            tr!(
                "Enter at most {most}, half of the size limit of the saved data, or raise that \
                 limit first.",
                most = size.checked_div(numbers::CAPTURES).unwrap_or_default()
            )
        })
    }

    /// Why it cannot go back to its default beside the other settings in `preferences`, if so.
    #[must_use]
    pub fn why_not_default(self, preferences: &Preferences) -> Option<String> {
        self.why_not_beside(self.number(&Preferences::default())?, preferences)
    }

    /// Changes its number in `preferences`; a setting that is no number, or a number it does not
    /// take, changes nothing.
    pub fn set_number(self, preferences: &mut Preferences, number: u32) {
        if self
            .numbers()
            .is_none_or(|numbers| !numbers.contains(&number))
            || self.why_not_beside(number, preferences).is_some()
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
            Self::ColumnWidth => {
                let display = &mut preferences.display;
                display.column_width = port.unwrap_or(display.column_width);
            }
            Self::PageSize => preferences.page_size = number,
            Self::ExpandRequests => preferences.expand_requests = number,
            Self::RetryAttempts => preferences.retry_attempts = number,
            Self::ToastSeconds => preferences.toast_seconds = number,
            Self::LargeRead => preferences.large_read = number,
            Self::ProductionConfirm => preferences.production_confirm = number,
            Self::QueryHistoryDays => preferences.query_history_days = number,
            Self::QueryHistoryItems => preferences.query_history_items = number,
            Self::KnownNamesDays => preferences.known_names_days = number,
            Self::UsageHistoryDays => preferences.usage_history_days = number,
            Self::ActivityDays => preferences.activity_days = number,
            Self::ActivityMib => preferences.activity_mib = number,
            Self::CaptureItems => preferences.capture_items = number,
            Self::CaptureMib => preferences.capture_mib = number,
            Self::SizeLimit => preferences.size_limit = number,
            _ => {}
        }
    }

    /// Whether it is on in `preferences`, when it is one that is on or off.
    #[must_use]
    pub const fn is_on(self, preferences: &Preferences) -> Option<bool> {
        match self {
            Self::FindEmulators => Some(preferences.find_emulators_at_start),
            Self::Capture => Some(preferences.capture),
            Self::SuccessToasts => Some(preferences.success_toasts),
            Self::CostMeter => Some(preferences.cost_meter),
            Self::GridLines => Some(preferences.display.grid_lines),
            Self::FixedColumnWidth => Some(preferences.display.fixed_column_width),
            Self::InlinePreviews => Some(preferences.display.inline_previews),
            Self::NumberGrouping => Some(preferences.display.number_grouping),
            Self::StringQuotes => Some(preferences.display.string_quotes),
            _ => None,
        }
    }

    /// Turns it on or off in `preferences`; one that is neither stays as it is.
    pub const fn turn(self, preferences: &mut Preferences, on: bool) {
        match self {
            Self::FindEmulators => preferences.find_emulators_at_start = on,
            Self::Capture => preferences.capture = on,
            Self::SuccessToasts => preferences.success_toasts = on,
            Self::CostMeter => preferences.cost_meter = on,
            Self::GridLines => preferences.display.grid_lines = on,
            Self::FixedColumnWidth => preferences.display.fixed_column_width = on,
            Self::InlinePreviews => preferences.display.inline_previews = on,
            Self::NumberGrouping => preferences.display.number_grouping = on,
            Self::StringQuotes => preferences.display.string_quotes = on,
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

    /// The number typed as `text` for a setting of `preferences`, or what is wrong with it.
    ///
    /// # Errors
    ///
    /// The sentence to show under the field.
    pub fn read_number_in(self, text: &str, preferences: &Preferences) -> Result<u32, String> {
        let number = self.read_number(text)?;
        self.why_not_beside(number, preferences)
            .map_or(Ok(number), Err)
    }

    /// Its text in `preferences`, when it is one; an identifier shown whole is no text.
    #[must_use]
    pub fn text(self, preferences: &Preferences) -> Option<String> {
        let display = &preferences.display;
        match self {
            Self::TimestampPattern => Some(display.timestamp_pattern.clone()),
            Self::EmptyStringLabel => Some(display.empty_string_label.clone()),
            Self::IdLength => Some(
                display
                    .id_length
                    .map_or_else(String::new, |length| length.to_string()),
            ),
            _ => None,
        }
    }

    /// Takes `text` into `preferences`; a setting that is no text stays as it is.
    ///
    /// # Errors
    ///
    /// The sentence to show under the field: the text is not taken.
    pub fn set_text(self, preferences: &mut Preferences, text: &str) -> Result<(), String> {
        let display = &mut preferences.display;
        let plain = |most: usize| {
            if is_plain_text(text, most) {
                Ok(text.to_owned())
            } else {
                Err(tr!(
                    "Enter from 1 to {most} characters, none of them invisible.",
                    most = most
                ))
            }
        };
        match self {
            Self::TimestampPattern => display.timestamp_pattern = plain(MAX_PATTERN_CHARS)?,
            Self::EmptyStringLabel => display.empty_string_label = plain(MAX_LABEL_CHARS)?,
            Self::IdLength => {
                let text = text.trim();
                let length = text
                    .parse()
                    .ok()
                    .filter(|length| ID_LENGTHS.contains(length));
                if length.is_none() && !text.is_empty() {
                    return Err(tr!(
                        "Enter a whole number from {least} to {most}, or nothing.",
                        least = ID_LENGTHS.start(),
                        most = ID_LENGTHS.end()
                    ));
                }
                display.id_length = length;
            }
            _ => {}
        }
        Ok(())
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
            Self::FindEmulators
            | Self::Capture
            | Self::SuccessToasts
            | Self::CostMeter
            | Self::GridLines
            | Self::FixedColumnWidth
            | Self::InlinePreviews
            | Self::NumberGrouping
            | Self::StringQuotes => self.is_on(preferences).map(on_off).unwrap_or_default(),
            Self::ToastPosition => corner_name(preferences.toast_position),
            Self::DataFont => font_name(preferences.display.data_font),
            Self::DataTextSize => points(preferences.display.data_text_size),
            Self::TimestampFormat => timestamps_name(preferences.display.timestamp_format),
            Self::FractionDigits => digits_name(preferences.display.fraction_digits),
            Self::GeopointFormat => geopoints_name(preferences.display.geopoint_format),
            Self::DigitGrouping => digit_grouping_name(preferences.display.digit_grouping),
            Self::IdLength if preferences.display.id_length.is_none() => tr!("Not shortened"),
            Self::IdLength | Self::TimestampPattern | Self::EmptyStringLabel => {
                self.text(preferences).unwrap_or_default()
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
            Self::FindEmulators
            | Self::Capture
            | Self::SuccessToasts
            | Self::CostMeter
            | Self::GridLines
            | Self::FixedColumnWidth
            | Self::InlinePreviews
            | Self::NumberGrouping
            | Self::StringQuotes => self.is_on(preferences) == self.is_on(&default),
            Self::ToastPosition => preferences.toast_position == default.toast_position,
            Self::DataFont
            | Self::DataTextSize
            | Self::TimestampFormat
            | Self::FractionDigits
            | Self::GeopointFormat
            | Self::DigitGrouping => self.chosen(preferences) == self.chosen(&default),
            Self::IdLength | Self::TimestampPattern | Self::EmptyStringLabel => {
                self.text(preferences) == self.text(&default)
            }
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
            Self::ToastPosition => preferences.toast_position = default.toast_position,
            Self::FindEmulators
            | Self::Capture
            | Self::SuccessToasts
            | Self::CostMeter
            | Self::GridLines
            | Self::FixedColumnWidth
            | Self::InlinePreviews
            | Self::NumberGrouping
            | Self::StringQuotes => {
                if let Some(on) = self.is_on(&default) {
                    self.turn(preferences, on);
                }
            }
            Self::SwitcherGrouping => preferences.switcher_grouping = default.switcher_grouping,
            Self::DataFont
            | Self::DataTextSize
            | Self::TimestampFormat
            | Self::FractionDigits
            | Self::GeopointFormat
            | Self::DigitGrouping => {
                if let Some(place) = self.chosen(&default) {
                    self.choose(preferences, place);
                }
            }
            Self::IdLength | Self::TimestampPattern | Self::EmptyStringLabel => {
                // Its default always fits.
                let _ = self.set_text(preferences, &self.text(&default).unwrap_or_default());
            }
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
            Self::ToastPosition => CORNERS.map(corner_name).to_vec(),
            Self::DataFont => DATA_FONTS.map(font_name).to_vec(),
            Self::DataTextSize => DataTextSize::ALL.map(points).to_vec(),
            Self::TimestampFormat => TIMESTAMPS.map(timestamps_name).to_vec(),
            Self::FractionDigits => FRACTIONS.map(digits_name).to_vec(),
            Self::GeopointFormat => GEOPOINTS.map(geopoints_name).to_vec(),
            Self::DigitGrouping => DIGIT_GROUPINGS.map(digit_grouping_name).to_vec(),
            Self::IdLength => vec![tr!("Not shortened")],
            Self::FindEmulators
            | Self::Capture
            | Self::SuccessToasts
            | Self::CostMeter
            | Self::GridLines
            | Self::FixedColumnWidth
            | Self::InlinePreviews
            | Self::NumberGrouping
            | Self::StringQuotes => {
                vec![on_off(true), on_off(false)]
            }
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
        let display = &preferences.display;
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
            Self::ToastPosition => place(
                CORNERS
                    .iter()
                    .position(|one| *one == preferences.toast_position),
            ),
            Self::SwitcherGrouping => place(
                GROUPINGS
                    .iter()
                    .position(|one| *one == preferences.switcher_grouping),
            ),
            Self::DataFont => place(DATA_FONTS.iter().position(|one| *one == display.data_font)),
            Self::DataTextSize => place(
                DataTextSize::ALL
                    .iter()
                    .position(|one| *one == display.data_text_size),
            ),
            Self::TimestampFormat => place(
                TIMESTAMPS
                    .iter()
                    .position(|one| *one == display.timestamp_format),
            ),
            Self::FractionDigits => place(
                FRACTIONS
                    .iter()
                    .position(|one| *one == display.fraction_digits),
            ),
            Self::GeopointFormat => place(
                GEOPOINTS
                    .iter()
                    .position(|one| *one == display.geopoint_format),
            ),
            Self::DigitGrouping => place(
                DIGIT_GROUPINGS
                    .iter()
                    .position(|one| *one == display.digit_grouping),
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
            Self::ToastPosition => {
                preferences.toast_position = CORNERS
                    .get(place)
                    .copied()
                    .unwrap_or(preferences.toast_position);
            }
            Self::SwitcherGrouping => {
                preferences.switcher_grouping = GROUPINGS
                    .get(place)
                    .copied()
                    .unwrap_or(preferences.switcher_grouping);
            }
            Self::DataFont => {
                let display = &mut preferences.display;
                display.data_font = DATA_FONTS.get(place).copied().unwrap_or(display.data_font);
            }
            Self::DataTextSize => {
                let display = &mut preferences.display;
                display.data_text_size = DataTextSize::ALL
                    .get(place)
                    .copied()
                    .unwrap_or(display.data_text_size);
            }
            Self::TimestampFormat => {
                let display = &mut preferences.display;
                display.timestamp_format = TIMESTAMPS
                    .get(place)
                    .copied()
                    .unwrap_or(display.timestamp_format);
            }
            Self::FractionDigits => {
                let display = &mut preferences.display;
                display.fraction_digits = FRACTIONS
                    .get(place)
                    .copied()
                    .unwrap_or(display.fraction_digits);
            }
            Self::GeopointFormat => {
                let display = &mut preferences.display;
                display.geopoint_format = GEOPOINTS
                    .get(place)
                    .copied()
                    .unwrap_or(display.geopoint_format);
            }
            Self::DigitGrouping => {
                let display = &mut preferences.display;
                display.digit_grouping = DIGIT_GROUPINGS
                    .get(place)
                    .copied()
                    .unwrap_or(display.digit_grouping);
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
pub const CORNERS: [ToastPosition; 4] = [
    ToastPosition::TopLeft,
    ToastPosition::TopRight,
    ToastPosition::BottomLeft,
    ToastPosition::BottomRight,
];

pub const DATA_FONTS: [DataFont; 2] = [DataFont::Monospace, DataFont::Interface];
pub const TIMESTAMPS: [TimestampFormat; 3] = [
    TimestampFormat::Iso8601,
    TimestampFormat::Locale,
    TimestampFormat::Custom,
];
pub const FRACTIONS: [FractionDigits; 8] = {
    let [none, one, two, three, four, five, six] = FRACTION_DIGITS;
    [
        FractionDigits::AsStored,
        FractionDigits::Fixed(none),
        FractionDigits::Fixed(one),
        FractionDigits::Fixed(two),
        FractionDigits::Fixed(three),
        FractionDigits::Fixed(four),
        FractionDigits::Fixed(five),
        FractionDigits::Fixed(six),
    ]
};
pub const GEOPOINTS: [GeopointFormat; 2] = [
    GeopointFormat::Decimal,
    GeopointFormat::DegreesMinutesSeconds,
];
pub const DIGIT_GROUPINGS: [DigitGrouping; 2] = [DigitGrouping::Locale, DigitGrouping::None];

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
pub fn corner_name(corner: ToastPosition) -> String {
    match corner {
        ToastPosition::TopLeft => tr!("Top left"),
        ToastPosition::TopRight => tr!("Top right"),
        ToastPosition::BottomLeft => tr!("Bottom left"),
        ToastPosition::BottomRight => tr!("Bottom right"),
    }
}

#[must_use]
pub fn font_name(font: DataFont) -> String {
    match font {
        DataFont::Monospace => tr!("Monospace"),
        DataFont::Interface => tr!("Interface font"),
    }
}

fn points(size: DataTextSize) -> String {
    size.points().to_string()
}

#[must_use]
pub fn timestamps_name(format: TimestampFormat) -> String {
    match format {
        TimestampFormat::Iso8601 => tr!("ISO 8601"),
        TimestampFormat::Locale => tr!("As dates elsewhere"),
        TimestampFormat::Custom => tr!("Your own pattern"),
    }
}

#[must_use]
pub fn digits_name(digits: FractionDigits) -> String {
    match digits {
        FractionDigits::AsStored => tr!("As stored"),
        FractionDigits::Fixed(digits) => digits.to_string(),
    }
}

#[must_use]
pub fn geopoints_name(format: GeopointFormat) -> String {
    match format {
        GeopointFormat::Decimal => tr!("Decimal degrees"),
        GeopointFormat::DegreesMinutesSeconds => tr!("Degrees, minutes and seconds"),
    }
}

#[must_use]
pub fn digit_grouping_name(grouping: DigitGrouping) -> String {
    match grouping {
        DigitGrouping::Locale => tr!("Grouped"),
        DigitGrouping::None => tr!("Not grouped"),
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

    /// The settings the engine has and the interface shows nowhere: one is changed by its own act.
    const WITHOUT_ROW: [&str; 2] = ["behavior.first_run_completed", "appearance.panels"];

    /// The least and the most a field takes are what the engine takes, and each setting is in the
    /// section that resets it.
    #[test]
    fn every_setting_acted_on_is_in_settings_with_its_key_and_its_range() {
        covers!("LOC-044", "ARC-052", "JOB-123");
        // Room for the most that one change may keep.
        let mut roomy = Settings::default();
        roomy.set("store.size_limit_mib", &2_048.into()).unwrap();
        for row in TABLE {
            let Some(setting) = setting_of(row.key) else {
                assert!(WITHOUT_ROW.contains(&row.key), "{} is not shown", row.key);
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
                let mut engine = roomy.clone();
                assert_eq!(
                    engine.set(key, &number.into()).is_ok(),
                    taken,
                    "{key} {number}"
                );
                assert_eq!(setting.read_number(&format!(" {number} ")).is_ok(), taken);
                let mut preferences = Preferences::from_settings(&roomy);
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
    fn what_one_change_keeps_is_at_most_half_of_the_saved_data() {
        covers!("LOC-044");
        let mut preferences = Preferences::default();
        let (capture, size) = (Setting::CaptureMib, Setting::SizeLimit);
        assert_eq!(capture.read_number_in("512", &preferences), Ok(512));
        let why = capture.read_number_in("513", &preferences).unwrap_err();
        assert!(why.contains("at most 512"), "{why}");
        capture.set_number(&mut preferences, 513);
        assert!(capture.is_default(&preferences), "it is not taken");

        size.set_number(&mut preferences, 2_048);
        capture.set_number(&mut preferences, 1_000);
        let why = size.read_number_in("1999", &preferences).unwrap_err();
        assert!(why.contains("at least 2000"), "{why}");
        assert!(size.why_not_default(&preferences).is_some());
        size.reset(&mut preferences);
        assert_eq!(preferences.size_limit, 2_048);
        // What the interface takes, the engine takes too.
        let kept = preferences.to_settings(&Settings::default());
        assert_eq!(Preferences::from_settings(&kept), preferences);
        capture.reset(&mut preferences);
        assert_eq!(size.why_not_default(&preferences), None);
    }

    /// A text is taken or refused as the engine takes or refuses it, and a refused one leaves
    /// the setting as it was.
    #[test]
    fn a_text_that_a_setting_takes_is_one_the_engine_takes() {
        covers!("UX-212");
        let long = "x".repeat(MAX_PATTERN_CHARS + 1);
        for (setting, taken, refused) in [
            (
                Setting::TimestampPattern,
                "dd.MM.yyyy",
                ["", "  ", "a\u{200b}b", long.as_str()],
            ),
            (
                Setting::EmptyStringLabel,
                "(empty)",
                ["", " ", "a\nb", long.as_str()],
            ),
            (Setting::IdLength, "12", ["7", "41", "x", "-9"]),
        ] {
            let mut preferences = Preferences::default();
            for text in refused {
                assert!(
                    setting.set_text(&mut preferences, text).is_err(),
                    "{text:?}"
                );
                assert!(setting.is_default(&preferences), "{text:?}");
            }
            setting.set_text(&mut preferences, taken).unwrap();
            assert_eq!(setting.text(&preferences).as_deref(), Some(taken));
            assert_eq!(setting.value_text(&preferences), taken);
            assert!(!setting.is_default(&preferences));
            let kept = preferences.to_settings(&Settings::default());
            assert_eq!(
                kept.get(key_of(setting).unwrap())
                    .unwrap()
                    .to_string()
                    .trim_matches('"'),
                taken
            );
            assert_eq!(Preferences::from_settings(&kept), preferences);
            setting.reset(&mut preferences);
            assert_eq!(preferences, Preferences::default());
        }
        let mut preferences = Preferences::default();
        Setting::IdLength.set_text(&mut preferences, "12").unwrap();
        Setting::IdLength.set_text(&mut preferences, " ").unwrap();
        assert_eq!(preferences.display.id_length, None);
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
