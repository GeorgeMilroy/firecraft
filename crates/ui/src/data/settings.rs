//! The display settings of the data views (UX-212, UX-346, UX-201, UX-204), as one plain value
//! the views are handed. Declaring them in the engine's table of settings, and reading them
//! from there, is not this module's: a later package does both and fills this struct.

use firecraft_engine::settings::TimeZone;

use crate::fonts::Type;
use crate::tokens::data as limits;

/// How a timestamp is written (`appearance.timestamp_format`, UX-212).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TimestampFormat {
    /// ISO 8601 to the microsecond, with the offset of the time zone it is shown in: the
    /// default.
    #[default]
    Iso8601,
    /// The locale's form.
    Locale,
    /// The pattern of `appearance.timestamp_pattern`.
    Custom,
}

/// How many fraction digits a double shows (`appearance.fraction_digits`, UX-212).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FractionDigits {
    /// As stored: the shortest text that reads back to the same double. The default.
    #[default]
    AsStored,
    /// A fixed count, from 0 to 6, rounding when the value has more.
    Fixed(u8),
}

/// How a geopoint is written (`appearance.geopoint_format`, UX-212).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GeopointFormat {
    /// Decimal degrees, the default.
    #[default]
    Decimal,
    /// Degrees, minutes and seconds.
    DegreesMinutesSeconds,
}

/// The face data values are drawn in (`appearance.data_font`, UX-346).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DataFont {
    /// The monospace face, the default.
    #[default]
    Monospace,
    /// The interface face.
    Interface,
}

/// The size data values are drawn at (`appearance.data_text_size`, UX-346): the sizes of the
/// type scale's `mono-small`, `mono` and `body` steps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DataTextSize {
    /// 12 points.
    Small,
    /// 14 points, the default.
    #[default]
    Regular,
    /// 16 points.
    Large,
}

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

/// The default of `appearance.timestamp_pattern`. Its letters are the syntax of the pattern,
/// not words, and are written as bytes so that they are not taken for interface text.
pub const DEFAULT_TIMESTAMP_PATTERN: &[u8] = b"yyyy-MM-dd HH:mm:ss.SSSSSS";

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            timestamp_format: TimestampFormat::default(),
            timestamp_pattern: String::from_utf8_lossy(DEFAULT_TIMESTAMP_PATTERN).into_owned(),
            time_zone: TimeZone::default(),
            number_grouping: false,
            fraction_digits: FractionDigits::default(),
            geopoint_format: GeopointFormat::default(),
            id_length: None,
            string_quotes: false,
            empty_string_label: String::from("\"\""),
            grid_lines: true,
            data_font: DataFont::default(),
            data_text_size: DataTextSize::default(),
            inline_previews: true,
            fixed_column_width: false,
            column_width: limits::COLUMN_DEFAULT,
        }
    }
}

impl DisplaySettings {
    /// The step of the type scale data values are drawn in.
    #[must_use]
    pub const fn data_type(&self) -> Type {
        match (self.data_font, self.data_text_size) {
            (DataFont::Monospace, DataTextSize::Small) => Type::MonoSmall,
            (DataFont::Monospace, DataTextSize::Regular) => Type::Mono,
            (DataFont::Interface, DataTextSize::Small) => Type::Caption,
            (DataFont::Interface, DataTextSize::Regular) => Type::Small,
            (_, DataTextSize::Large) => Type::Body,
        }
    }

    /// The font data values are drawn in.
    #[must_use]
    pub fn data_font_id(&self) -> egui::FontId {
        let size = self.data_type().font().size;
        match self.data_font {
            DataFont::Monospace => egui::FontId::monospace(size),
            DataFont::Interface => egui::FontId::proportional(size),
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
