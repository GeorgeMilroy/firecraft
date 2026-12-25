//! How the data views show values (UX-212, UX-346, UX-201, UX-204), and whether the interface
//! groups the digits of its own numbers (ARC-094).
//!
//! These settings change what is drawn and nothing else: what is copied, edited or exported is
//! the value itself. A text among them is drawn beside the user's data, so one that is too long,
//! or that holds a character not drawn as itself, is refused with `settings.invalid_value`.

use firecraft_model::{Error, StaticText, must_escape, text};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Section, Setting, invalid, read, setting, to_value};

/// How a timestamp is written (`appearance.timestamp_format`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TimestampFormat {
    /// ISO 8601 to the microsecond, with the offset of the time zone it is shown in.
    #[default]
    #[serde(rename = "iso_8601")]
    Iso8601,
    /// The locale's form.
    #[serde(rename = "locale")]
    Locale,
    /// The pattern of `appearance.timestamp_pattern`.
    #[serde(rename = "custom")]
    Custom,
}

/// How many fraction digits a double shows (`appearance.fraction_digits`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FractionDigits {
    /// As stored: the shortest text that reads back to the same double.
    #[default]
    AsStored,
    /// A fixed count, from 0 to 6, rounding when the value has more.
    Fixed(u8),
}

/// How a geopoint is written (`appearance.geopoint_format`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeopointFormat {
    /// Decimal degrees.
    #[default]
    Decimal,
    /// Degrees, minutes and seconds.
    DegreesMinutesSeconds,
}

/// The face data values are drawn in (`appearance.data_font`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataFont {
    /// The monospace face.
    #[default]
    Monospace,
    /// The interface face.
    Interface,
}

/// The size data values are drawn at (`appearance.data_text_size`), kept as its points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DataTextSize {
    /// 12 points.
    Small,
    /// 14 points.
    #[default]
    Regular,
    /// 16 points.
    Large,
}

impl DataTextSize {
    /// Every size, from the smallest.
    pub const ALL: [Self; 3] = [Self::Small, Self::Regular, Self::Large];

    /// The size in points.
    #[must_use]
    pub const fn points(self) -> u8 {
        match self {
            Self::Small => 12,
            Self::Regular => 14,
            Self::Large => 16,
        }
    }
}

/// Whether the digits of the interface's own numbers are grouped
/// (`appearance.digit_grouping`, ARC-094).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DigitGrouping {
    /// As the locale groups them.
    #[default]
    Locale,
    /// Not at all.
    None,
}

/// The default of `appearance.timestamp_pattern`.
pub const DEFAULT_TIMESTAMP_PATTERN: &str = "yyyy-MM-dd HH:mm:ss.SSSSSS";
/// The default of `appearance.empty_string_label`.
pub const DEFAULT_EMPTY_STRING_LABEL: &str = "\"\"";
/// The most characters of a timestamp pattern.
pub const MAX_PATTERN_CHARS: usize = 64;
/// The most characters of the label of an empty string.
pub const MAX_LABEL_CHARS: usize = 40;
/// The lengths an identifier may be shortened to.
pub const ID_LENGTHS: std::ops::RangeInclusive<u8> = 8..=40;
/// The most fraction digits that can be fixed.
pub const MAX_FRACTION_DIGITS: u8 = 6;
/// The widths of columns of a fixed width, in points.
pub const COLUMN_WIDTHS: std::ops::RangeInclusive<u16> = 64..=480;
/// The default of [`COLUMN_WIDTHS`].
pub const DEFAULT_COLUMN_WIDTH: u16 = 160;

/// `appearance.fraction_digits` as stored, and `appearance.id_length` when nothing is shortened.
const AS_STORED: &str = "as_stored";
const NOT_SHORTENED: &str = "none";

/// See the module documentation. Each member is the setting `appearance.` with its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    pub timestamp_format: TimestampFormat,
    /// `yyyy`, `MM`, `dd`, `HH`, `mm`, `ss`, `SSS`, `SSSSSS` and `XXX` stand for the parts of a
    /// time; text in single quotes is literal.
    pub timestamp_pattern: String,
    /// Whether the digits of a data value are grouped.
    pub number_grouping: bool,
    pub fraction_digits: FractionDigits,
    pub geopoint_format: GeopointFormat,
    /// How many characters of an identifier are shown, or all of them.
    pub id_length: Option<u8>,
    pub string_quotes: bool,
    pub empty_string_label: String,
    pub grid_lines: bool,
    pub data_font: DataFont,
    pub data_text_size: DataTextSize,
    pub fixed_column_width: bool,
    /// In points.
    pub column_width: u16,
    pub inline_previews: bool,
    pub digit_grouping: DigitGrouping,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            timestamp_format: TimestampFormat::default(),
            timestamp_pattern: String::from(DEFAULT_TIMESTAMP_PATTERN),
            number_grouping: false,
            fraction_digits: FractionDigits::default(),
            geopoint_format: GeopointFormat::default(),
            id_length: None,
            string_quotes: false,
            empty_string_label: String::from(DEFAULT_EMPTY_STRING_LABEL),
            grid_lines: true,
            data_font: DataFont::default(),
            data_text_size: DataTextSize::default(),
            fixed_column_width: false,
            column_width: DEFAULT_COLUMN_WIDTH,
            inline_previews: true,
            digit_grouping: DigitGrouping::default(),
        }
    }
}

/// The rows of the table of settings, in the order of the screen.
pub(super) const ROWS: [Setting; 15] = [
    row("appearance.data_font"),
    row("appearance.data_text_size"),
    row("appearance.grid_lines"),
    row("appearance.fixed_column_width"),
    row("appearance.column_width"),
    row("appearance.inline_previews"),
    row("appearance.timestamp_format"),
    row("appearance.timestamp_pattern"),
    row("appearance.number_grouping"),
    row("appearance.fraction_digits"),
    row("appearance.geopoint_format"),
    row("appearance.id_length"),
    row("appearance.string_quotes"),
    row("appearance.empty_string_label"),
    row("appearance.digit_grouping"),
];

const fn row(key: &'static str) -> Setting {
    setting(key, Section::Appearance)
}

/// The row's own `key`, when it is a setting of this module.
pub(super) fn key(key: &str) -> Option<&'static str> {
    ROWS.iter().find(|row| row.key == key).map(|row| row.key)
}

/// The key as static text, for the fact of an error.
pub(super) fn key_text(key: &str) -> Option<StaticText> {
    Some(match key {
        "appearance.data_font" => text!("appearance.data_font"),
        "appearance.data_text_size" => text!("appearance.data_text_size"),
        "appearance.grid_lines" => text!("appearance.grid_lines"),
        "appearance.fixed_column_width" => text!("appearance.fixed_column_width"),
        "appearance.column_width" => text!("appearance.column_width"),
        "appearance.inline_previews" => text!("appearance.inline_previews"),
        "appearance.timestamp_format" => text!("appearance.timestamp_format"),
        "appearance.timestamp_pattern" => text!("appearance.timestamp_pattern"),
        "appearance.number_grouping" => text!("appearance.number_grouping"),
        "appearance.fraction_digits" => text!("appearance.fraction_digits"),
        "appearance.geopoint_format" => text!("appearance.geopoint_format"),
        "appearance.id_length" => text!("appearance.id_length"),
        "appearance.string_quotes" => text!("appearance.string_quotes"),
        "appearance.empty_string_label" => text!("appearance.empty_string_label"),
        "appearance.digit_grouping" => text!("appearance.digit_grouping"),
        _ => return None,
    })
}

/// Whether `text` can be a setting of at most `most` characters that is drawn beside data.
#[must_use]
pub fn is_plain_text(text: &str, most: usize) -> bool {
    !text.trim().is_empty() && text.chars().nth(most).is_none() && !text.chars().any(must_escape)
}

/// The JSON Schema of the value of `key`, a setting of this module.
pub(super) fn value_schema(key: &str) -> Value {
    let names = |values: Vec<Value>| json!({ "type": "string", "enum": values });
    let words = |most: usize| {
        json!({
            "description": "At least one character that is not a space, and no control or format \
                            character.",
            "type": "string",
            "minLength": 1,
            "maxLength": most,
        })
    };
    match key {
        "appearance.data_font" => names(vec![
            to_value(&DataFont::Monospace),
            to_value(&DataFont::Interface),
        ]),
        "appearance.data_text_size" => {
            json!({ "type": "integer", "enum": DataTextSize::ALL.map(DataTextSize::points) })
        }
        "appearance.column_width" => json!({
            "type": "integer",
            "minimum": COLUMN_WIDTHS.start(),
            "maximum": COLUMN_WIDTHS.end(),
        }),
        "appearance.timestamp_format" => names(vec![
            to_value(&TimestampFormat::Iso8601),
            to_value(&TimestampFormat::Locale),
            to_value(&TimestampFormat::Custom),
        ]),
        "appearance.timestamp_pattern" => words(MAX_PATTERN_CHARS),
        "appearance.empty_string_label" => words(MAX_LABEL_CHARS),
        "appearance.fraction_digits" => json!({ "oneOf": [
            { "const": AS_STORED },
            { "type": "integer", "minimum": 0, "maximum": MAX_FRACTION_DIGITS },
        ] }),
        "appearance.geopoint_format" => names(vec![
            to_value(&GeopointFormat::Decimal),
            to_value(&GeopointFormat::DegreesMinutesSeconds),
        ]),
        "appearance.id_length" => json!({ "oneOf": [
            { "const": NOT_SHORTENED },
            { "type": "integer", "minimum": ID_LENGTHS.start(), "maximum": ID_LENGTHS.end() },
        ] }),
        "appearance.digit_grouping" => names(vec![
            to_value(&DigitGrouping::Locale),
            to_value(&DigitGrouping::None),
        ]),
        _ => json!({ "type": "boolean" }),
    }
}

impl Display {
    /// The value of `key`, a setting of this module.
    pub(super) fn get(&self, key: &str) -> Option<Value> {
        Some(match key {
            "appearance.data_font" => to_value(&self.data_font),
            "appearance.data_text_size" => Value::from(self.data_text_size.points()),
            "appearance.grid_lines" => Value::from(self.grid_lines),
            "appearance.fixed_column_width" => Value::from(self.fixed_column_width),
            "appearance.column_width" => Value::from(self.column_width),
            "appearance.inline_previews" => Value::from(self.inline_previews),
            "appearance.timestamp_format" => to_value(&self.timestamp_format),
            "appearance.timestamp_pattern" => Value::from(self.timestamp_pattern.as_str()),
            "appearance.number_grouping" => Value::from(self.number_grouping),
            "appearance.fraction_digits" => match self.fraction_digits {
                FractionDigits::AsStored => Value::from(AS_STORED),
                FractionDigits::Fixed(digits) => Value::from(digits),
            },
            "appearance.geopoint_format" => to_value(&self.geopoint_format),
            "appearance.id_length" => match self.id_length {
                None => Value::from(NOT_SHORTENED),
                Some(length) => Value::from(length),
            },
            "appearance.string_quotes" => Value::from(self.string_quotes),
            "appearance.empty_string_label" => Value::from(self.empty_string_label.as_str()),
            "appearance.digit_grouping" => to_value(&self.digit_grouping),
            _ => return None,
        })
    }

    /// Sets `key`, a setting of this module, to `value`; one that does not fit changes nothing.
    pub(super) fn set(&mut self, key: &'static str, value: &Value) -> Result<(), Error> {
        let words = |most: usize| {
            let text: String = read(key, value)?;
            if is_plain_text(&text, most) {
                Ok(text)
            } else {
                Err(invalid(key))
            }
        };
        match key {
            "appearance.data_font" => self.data_font = read(key, value)?,
            "appearance.data_text_size" => {
                let points: u8 = read(key, value)?;
                self.data_text_size = DataTextSize::ALL
                    .into_iter()
                    .find(|size| size.points() == points)
                    .ok_or_else(|| invalid(key))?;
            }
            "appearance.grid_lines" => self.grid_lines = read(key, value)?,
            "appearance.fixed_column_width" => self.fixed_column_width = read(key, value)?,
            "appearance.column_width" => {
                let width: u16 = read(key, value)?;
                if !COLUMN_WIDTHS.contains(&width) {
                    return Err(invalid(key));
                }
                self.column_width = width;
            }
            "appearance.inline_previews" => self.inline_previews = read(key, value)?,
            "appearance.timestamp_format" => self.timestamp_format = read(key, value)?,
            "appearance.timestamp_pattern" => self.timestamp_pattern = words(MAX_PATTERN_CHARS)?,
            "appearance.number_grouping" => self.number_grouping = read(key, value)?,
            "appearance.fraction_digits" => {
                self.fraction_digits = if value.as_str() == Some(AS_STORED) {
                    FractionDigits::AsStored
                } else {
                    let digits: u8 = read(key, value)?;
                    if digits > MAX_FRACTION_DIGITS {
                        return Err(invalid(key));
                    }
                    FractionDigits::Fixed(digits)
                };
            }
            "appearance.geopoint_format" => self.geopoint_format = read(key, value)?,
            "appearance.id_length" => {
                self.id_length = if value.as_str() == Some(NOT_SHORTENED) {
                    None
                } else {
                    let length: u8 = read(key, value)?;
                    if !ID_LENGTHS.contains(&length) {
                        return Err(invalid(key));
                    }
                    Some(length)
                };
            }
            "appearance.string_quotes" => self.string_quotes = read(key, value)?,
            "appearance.empty_string_label" => self.empty_string_label = words(MAX_LABEL_CHARS)?,
            "appearance.digit_grouping" => self.digit_grouping = read(key, value)?,
            _ => return Err(invalid(key)),
        }
        Ok(())
    }
}
