//! The display settings of the data views (UX-212, UX-346, UX-201, UX-204), as one plain value
//! the views are handed: the engine's settings of the same names ([`Display`]), with the time
//! zone of ARC-072.

pub use firecraft_engine::settings::display::{
    DataFont, DataTextSize, FractionDigits, GeopointFormat, TimestampFormat,
};
use firecraft_engine::settings::{Display, TimeZone, display};

use crate::tokens::data as limits;

/// Every display setting of the data views, each with the default its row gives. These change
/// only what is drawn: copy, edit and export always use the exact value (UX-066, UX-212).
///
/// | Member | Setting | Default |
/// | --- | --- | --- |
/// | `timestamp_format` | `appearance.timestamp_format` | ISO 8601 |
/// | `timestamp_pattern` | `appearance.timestamp_pattern` | `yyyy-MM-dd HH:mm:ss.SSSSSS` |
/// | `time_zone` | `appearance.time_zone` (ARC-072) | the system's |
/// | `number_grouping` | `appearance.number_grouping` | off |
/// | `fraction_digits` | `appearance.fraction_digits` | as stored |
/// | `geopoint_format` | `appearance.geopoint_format` | decimal degrees |
/// | `id_length` | `appearance.id_length` (8 to 40, or none) | not shortened |
/// | `string_quotes` | `appearance.string_quotes` | off |
/// | `empty_string_label` | `appearance.empty_string_label` | `""` |
/// | `grid_lines` | `appearance.grid_lines` | on |
/// | `data_font` | `appearance.data_font` (UX-346) | `monospace` |
/// | `data_text_size` | `appearance.data_text_size` (UX-346) | 14 |
/// | `inline_previews` | `appearance.inline_previews` (UX-204) | on |
/// | `fixed_column_width` | `appearance.fixed_column_width` (UX-201) | off |
/// | `column_width` | `appearance.column_width` (UX-201, 64 to 480) | 160 |
#[derive(Clone, Debug, PartialEq)]
pub struct DisplaySettings {
    /// `appearance.timestamp_format`.
    pub timestamp_format: TimestampFormat,
    /// `appearance.timestamp_pattern`: `yyyy`, `MM`, `dd`, `HH`, `mm`, `ss`, `SSS`, `SSSSSS` and
    /// `XXX` stand for the year, month, day, hour, minute, second, milliseconds, microseconds
    /// and offset; text in single quotes is literal.
    pub timestamp_pattern: String,
    /// `appearance.time_zone`: the zone timestamps are shown in (ARC-072).
    pub time_zone: TimeZone,
    /// `appearance.number_grouping`: whether the digits of a data value are grouped. It alone
    /// decides that; `appearance.digit_grouping` governs the interface's own numbers (ARC-094).
    pub number_grouping: bool,
    /// `appearance.fraction_digits`.
    pub fraction_digits: FractionDigits,
    /// `appearance.geopoint_format`.
    pub geopoint_format: GeopointFormat,
    /// `appearance.id_length`: identifiers shortened to this many characters, from 8 to 40, or
    /// not shortened.
    pub id_length: Option<u8>,
    /// `appearance.string_quotes`: quotes around strings.
    pub string_quotes: bool,
    /// `appearance.empty_string_label`: what an empty string shows.
    pub empty_string_label: String,
    /// `appearance.grid_lines`.
    pub grid_lines: bool,
    /// `appearance.data_font`.
    pub data_font: DataFont,
    /// `appearance.data_text_size`.
    pub data_text_size: DataTextSize,
    /// `appearance.inline_previews`: one-line previews of maps and arrays.
    pub inline_previews: bool,
    /// `appearance.fixed_column_width`.
    pub fixed_column_width: bool,
    /// `appearance.column_width`, in points, from 64 to 480.
    pub column_width: f32,
}

/// The default of `appearance.timestamp_pattern`.
pub const DEFAULT_TIMESTAMP_PATTERN: &[u8] = display::DEFAULT_TIMESTAMP_PATTERN.as_bytes();

impl Default for DisplaySettings {
    fn default() -> Self {
        Self::of(&Display::default(), TimeZone::default())
    }
}

impl DisplaySettings {
    /// What the settings `kept` say, with timestamps in `time_zone`.
    #[must_use]
    pub fn of(kept: &Display, time_zone: TimeZone) -> Self {
        Self {
            timestamp_format: kept.timestamp_format,
            timestamp_pattern: kept.timestamp_pattern.clone(),
            time_zone,
            number_grouping: kept.number_grouping,
            fraction_digits: kept.fraction_digits,
            geopoint_format: kept.geopoint_format,
            id_length: kept.id_length,
            string_quotes: kept.string_quotes,
            empty_string_label: kept.empty_string_label.clone(),
            grid_lines: kept.grid_lines,
            data_font: kept.data_font,
            data_text_size: kept.data_text_size,
            inline_previews: kept.inline_previews,
            fixed_column_width: kept.fixed_column_width,
            column_width: f32::from(kept.column_width),
        }
    }

    /// `id_length` within its range: a value outside 8 to 40 is held to the nearest end.
    #[must_use]
    pub fn id_length(&self) -> Option<usize> {
        self.id_length
            .map(|length| usize::from(length.clamp(limits::ID_LENGTH_MIN, limits::ID_LENGTH_MAX)))
    }

    /// `column_width` within 64 to 480 points; a width that is not a number is the default.
    #[must_use]
    pub fn column_width(&self) -> f32 {
        if self.column_width.is_finite() {
            self.column_width
                .clamp(limits::COLUMN_MIN, limits::COLUMN_MAX)
        } else {
            limits::COLUMN_DEFAULT
        }
    }
}
