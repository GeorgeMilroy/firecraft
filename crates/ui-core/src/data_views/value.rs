//! A value on screen (UX-066, UX-102, UX-107, UX-204, UX-212, FS-023 to FS-026, SEC-030): the
//! one family of functions that turns a [`Value`] into what a cell, a tree node or an
//! inspector line shows.
//!
//! [`show`] gives a [`Shown`]: the text drawn, at most [`SHOWN_CHARACTERS`] characters and an
//! ellipsis; the type; what assistive technology is told; the reasons, if any, the value is
//! **Shown approximately**; and for a timestamp its UTC form for the tooltip. An absent field,
//! null and the empty string are three different results (UX-102). [`show_whole`] is the whole
//! value as **Expand value** shows it, and [`display_text`] the uncut text that Find searches
//! (UX-108).
//!
//! Text from data is inert (SEC-030): it is only ever drawn as text. A control character, a
//! format character (category Cf) or a line or paragraph separator would not be drawn as
//! itself, so it is drawn as the visible mark of SEC-128 and the value is marked as shown
//! approximately; copy, edit and export use the value itself, never this text (UX-066).
//!
//! Which characters are right-to-left (bidirectional class R or AL) and which are combining
//! marks of the scripts UX-066 names is decided by the Unicode blocks those characters live
//! in: the workspace has no table of Unicode properties, and the blocks cover every such
//! character the embedded fonts can draw. A character the fonts cannot draw at all is marked
//! by `mark_missing_glyphs`, which asks the fonts.

use firecraft_engine::settings::TimeZone;
use firecraft_i18n::tr;
use firecraft_model::firestore::{
    DatabaseName, GeoPoint, Kind, Map, Timestamp, Value, same_double,
};
use firecraft_model::json::Style;
use firecraft_model::outside::{ELLIPSIS, MARK};
use firecraft_model::typed_json::{text as editor, write_value};
use firecraft_model::{UtcTime, must_escape};

use super::settings::{
    DEFAULT_TIMESTAMP_PATTERN, DisplaySettings, FractionDigits, GeopointFormat, TimestampFormat,
};
use crate::dates::{self, SystemTime};
use crate::tokens::data::{
    self as limits, ARC_MINUTES, DIGIT_GROUP, FIELD_DIGITS, HEX_PREVIEW_BYTES, MICRO_DIGITS,
    MICROS_PER_MILLI, MILLI_DIGITS, MILLIS_PER_SECOND, MINUTE_SECONDS, NANOS_PER_MICRO,
    OFFSET_LETTERS, SHOWN_CHARACTERS, VECTOR_PREVIEW, YEAR_DIGITS,
};

/// What the formatting of a value follows: the display settings, the database references are
/// written relative to, and the system's time zone where timestamps follow it.
#[derive(Clone, Copy, Debug)]
pub struct ShowContext<'a> {
    /// The display settings (UX-212).
    pub settings: &'a DisplaySettings,
    /// The database the value was read from: a reference into it is written as its path.
    pub this: &'a DatabaseName,
    /// The system's time zone, as the host reports it (ARC-072); without it, or where it
    /// reports none, "the system's time zone" is UTC.
    pub system: Option<&'a SystemTime>,
}

/// Why a value carries the mark **Shown approximately** (UX-066).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Approximation {
    /// It holds a character that no available font draws, or one that is not drawn as itself
    /// (a control or format character), shown as a mark (UX-067, SEC-128).
    Glyph,
    /// A display setting shows it with less precision than it has (UX-212).
    Precision,
    /// It holds a right-to-left character, which the toolkit may not order correctly (KC-087).
    RightToLeft,
    /// It holds a combining mark the toolkit may not place correctly (KC-087).
    CombiningMark,
}

impl Approximation {
    /// Why, as the mark's tooltip says it.
    #[must_use]
    pub fn reason(self) -> String {
        match self {
            Self::Glyph => tr!(
                "It holds a character that no available font draws, or that is not drawn as itself; a mark stands in its place."
            ),
            Self::Precision => {
                tr!("A display setting shows it with less precision than it has.")
            }
            Self::RightToLeft => {
                tr!("It holds right-to-left text, which may not be drawn in its true order.")
            }
            Self::CombiningMark => {
                tr!("It holds a combining mark that may not be drawn as it should.")
            }
        }
    }
}

/// The words of the mark itself.
#[must_use]
pub fn approximately_label() -> String {
    tr!("Shown approximately")
}

/// A value as a view shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct Shown {
    /// The value's type; `None` for an absent field.
    pub kind: Option<Kind>,
    /// The text drawn: at most [`SHOWN_CHARACTERS`] characters, then an ellipsis when cut.
    pub text: String,
    /// What assistive technology is told the value is.
    pub accessible: String,
    /// The length of the whole text, in characters.
    pub full_chars: usize,
    /// Whether `text` was cut at [`SHOWN_CHARACTERS`] characters.
    pub cut: bool,
    /// Why the value is shown approximately; empty when it is shown exactly.
    pub approximate: Vec<Approximation>,
    /// Whether the text is a stand-in rather than the value's own text (the label of the empty
    /// string, the summary of a container), drawn in the muted color.
    pub stand_in: bool,
    /// A timestamp's RFC 3339 form in UTC, shown on hover and on focus (FS-024).
    pub utc: Option<String>,
    /// A string that parses whole as an absolute `http` or `https` URL: a link, opened only
    /// through SEC-032.
    pub link: Option<String>,
}

/// The text shown is the value (SEC-091): its length and marks only.
impl std::fmt::Debug for Shown {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("shown"))
            .field(crate::wire!("kind"), &self.kind)
            .field(crate::wire!("full_chars"), &self.full_chars)
            .field(crate::wire!("cut"), &self.cut)
            .field(crate::wire!("approximate"), &self.approximate)
            .field(crate::wire!("stand_in"), &self.stand_in)
            .finish_non_exhaustive()
    }
}

impl Shown {
    fn new(kind: Option<Kind>, text: String) -> Self {
        Self {
            kind,
            accessible: text.clone(),
            full_chars: text.chars().count(),
            text,
            cut: false,
            approximate: Vec::new(),
            stand_in: false,
            utc: None,
            link: None,
        }
    }

    fn approximately(mut self, reason: Approximation) -> Self {
        self.add(reason);
        self
    }

    /// Adds a reason, once.
    pub fn add(&mut self, reason: Approximation) {
        if !self.approximate.contains(&reason) {
            self.approximate.push(reason);
        }
    }

    /// Cuts the text at [`SHOWN_CHARACTERS`] characters, and says the full length in the
    /// accessible value (UX-107).
    fn cut_long(mut self) -> Self {
        if let Some((index, _)) = self.text.char_indices().nth(SHOWN_CHARACTERS) {
            self.text.truncate(index);
            self.text.push(ELLIPSIS);
            self.cut = true;
            self.accessible = cut_accessible(&self.text, self.full_chars);
        }
        self
    }

    /// The tooltip of the value: its UTC form, and why it is shown approximately.
    #[must_use]
    pub fn tooltip(&self) -> Option<String> {
        let mut lines = Vec::new();
        if let Some(utc) = &self.utc {
            lines.push(tr!("{time} in UTC", time = utc.as_str()));
        }
        if !self.approximate.is_empty() {
            lines.push(approximately_label());
            lines.extend(self.approximate.iter().map(|reason| reason.reason()));
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}

/// The accessible value of a cut text: the text, and the full length (UX-107).
#[must_use]
pub fn cut_accessible(text: &str, full_chars: usize) -> String {
    tr!(
        one: "{text}, cut short; {count} character in all",
        other: "{text}, cut short; {count} characters in all",
        count = full_chars,
        text = text,
    )
}

/// `value` as a view shows it; `None` is a field the row does not have (UX-102).
#[must_use]
pub fn show(value: Option<&Value>, cx: &ShowContext<'_>) -> Shown {
    let Some(value) = value else {
        let mut shown = Shown::new(None, String::new());
        shown.accessible = tr!(context: "a field the row lacks", "absent");
        return shown;
    };
    let settings = cx.settings;
    let kind = Some(value.kind());
    let shown = match value {
        Value::Null => {
            let mut shown = Shown::new(kind, write_value(value, cx.this, Style::Compact));
            shown.accessible = tr!(context: "the null value", "null");
            shown
        }
        Value::Boolean(flag) => Shown::new(kind, editor::format_boolean(*flag)),
        Value::Integer(number) => Shown::new(kind, integer_text(*number, settings)),
        Value::Double(number) => {
            let (text, exact) = double_text(*number, settings);
            let shown = Shown::new(kind, text);
            if exact {
                shown
            } else {
                shown.approximately(Approximation::Precision)
            }
        }
        Value::Timestamp(time) => {
            let (text, exact) = timestamp_text(*time, cx);
            let mut shown = Shown::new(kind, text);
            shown.utc = Some(time.format_rfc3339());
            if !exact {
                shown.add(Approximation::Precision);
            }
            shown
        }
        Value::String(text) if text.is_empty() => {
            let mut shown = Shown::new(kind, settings.empty_string_label.clone());
            shown.accessible = tr!("empty string");
            shown.stand_in = true;
            shown
        }
        Value::String(text) => {
            let (clean, reasons) = inert(text);
            let mut shown = Shown::new(kind, quoted(clean, settings));
            for reason in reasons {
                shown.add(reason);
            }
            shown.link = link(text).map(str::to_owned);
            shown
        }
        Value::Bytes(bytes) => Shown::new(kind, bytes_text(bytes)),
        Value::Reference(reference) => {
            let (clean, reasons) = inert(&editor::format_reference(reference, cx.this));
            let mut shown = Shown::new(kind, clean);
            for reason in reasons {
                shown.add(reason);
            }
            shown
        }
        Value::GeoPoint(point) => {
            let (text, exact) = geopoint_text(*point, settings);
            let shown = Shown::new(kind, text);
            if exact {
                shown
            } else {
                shown.approximately(Approximation::Precision)
            }
        }
        Value::Array(items) => container(
            kind,
            cx,
            |out| preview_array(items, cx, out),
            || tr!(one: "{count} item", other: "{count} items", count = items.len()),
        ),
        Value::Map(map) => return show_fields(map, cx),
        Value::Vector(values) => Shown::new(kind, vector_text(values)),
    };
    shown.cut_long()
}

/// A map, or the fields of a record, as a view shows a map.
#[must_use]
pub fn show_fields(map: &Map, cx: &ShowContext<'_>) -> Shown {
    container(
        Some(Kind::Map),
        cx,
        |out| preview_map(map, cx, out),
        || tr!(one: "{count} field", other: "{count} fields", count = map.len()),
    )
    .cut_long()
}

/// A map or an array: its one-line preview when previews are on (UX-204), its count of entries
/// otherwise.
fn container(
    kind: Option<Kind>,
    cx: &ShowContext<'_>,
    preview: impl FnOnce(&mut Preview),
    summary: impl FnOnce() -> String,
) -> Shown {
    if cx.settings.inline_previews {
        let mut out = Preview::default();
        preview(&mut out);
        let mut shown = Shown::new(kind, out.text);
        shown.full_chars = out.full_chars.max(shown.full_chars);
        for reason in out.reasons {
            shown.add(reason);
        }
        shown
    } else {
        let mut shown = Shown::new(kind, summary());
        shown.stand_in = true;
        shown
    }
}

/// An identifier as a view shows it: inert, and shortened to `appearance.id_length` when it is
/// set, with an ellipsis and the full length in the accessible value.
#[must_use]
pub fn show_id(id: &str, settings: &DisplaySettings) -> Shown {
    let (clean, reasons) = inert(id);
    let mut shown = Shown::new(None, clean);
    for reason in reasons {
        shown.add(reason);
    }
    let limit = settings.id_length().unwrap_or(SHOWN_CHARACTERS);
    if let Some((index, _)) = shown.text.char_indices().nth(limit) {
        shown.text.truncate(index);
        shown.text.push(ELLIPSIS);
        shown.cut = true;
        shown.accessible = cut_accessible(&shown.text, shown.full_chars);
    }
    shown
}

/// How many characters a value of `kind` takes under the settings of `cx`, where they
/// alone say it: a timestamp and a geopoint, whatever they are.
#[must_use]
pub fn characters_of(kind: Kind, cx: &ShowContext<'_>) -> Option<usize> {
    let sample = match kind {
        Kind::Timestamp => Value::Timestamp(Timestamp::EPOCH),
        Kind::GeoPoint => Value::GeoPoint(GeoPoint {
            latitude: -limits::ARC_MINUTES,
            longitude: -limits::ARC_MINUTES,
        }),
        _ => return None,
    };
    Some(show(Some(&sample), cx).text.chars().count())
}

/// The whole of `value` as **Expand value** and the details show it (UX-107): a string whole,
/// inert; a map, an array or a vector as indented Typed JSON, which shows every number and time as
/// it is; anything else as its cell shows it. It says as a cell does why it is shown
/// approximately.
#[must_use]
pub fn show_whole(value: &Value, cx: &ShowContext<'_>) -> Shown {
    let (text, reasons) = match value {
        Value::String(text) if !text.is_empty() => {
            let (clean, reasons) = inert_lines(text);
            (quoted(clean, cx.settings), reasons)
        }
        Value::Array(_) | Value::Map(_) | Value::Vector(_) => {
            inert_lines(&write_value(value, cx.this, Style::Indented))
        }
        other => return show(Some(other), cx),
    };
    let mut shown = Shown::new(Some(value.kind()), text);
    for reason in reasons {
        shown.add(reason);
    }
    shown
}

/// The text of [`show_whole`].
#[must_use]
pub fn full_text(value: &Value, cx: &ShowContext<'_>) -> String {
    show_whole(value, cx).text
}

/// `clean` as a string value is shown.
fn quoted(clean: String, settings: &DisplaySettings) -> String {
    if settings.string_quotes {
        format!("\"{clean}\"")
    } else {
        clean
    }
}

/// `text` made inert line by line: its line breaks stay line breaks, as a popover that shows a
/// whole value draws them, and every other character [`inert`] marks is marked.
fn inert_lines(text: &str) -> (String, Vec<Approximation>) {
    let mut all = Vec::new();
    let mut lines = Vec::new();
    for line in text.split('\n') {
        let (line, reasons) = inert(line.strip_suffix('\r').unwrap_or(line));
        lines.push(line);
        for reason in reasons {
            if !all.contains(&reason) {
                all.push(reason);
            }
        }
    }
    (lines.join("\n"), all)
}

/// The text a view displays for `value`, uncut: what Find searches (UX-108).
#[must_use]
pub fn display_text(value: Option<&Value>, cx: &ShowContext<'_>) -> String {
    match value {
        Some(Value::String(text)) if !text.is_empty() => quoted(inert(text).0, cx.settings),
        other => show(other, cx).text,
    }
}

/// `text` made inert for drawing (SEC-030): every character [`must_escape`] names becomes the
/// visible mark of SEC-128. Returns the reasons the result is shown approximately: a mark
/// stood in for a character, a right-to-left character, a combining mark (UX-066).
#[must_use]
pub fn inert(text: &str) -> (String, Vec<Approximation>) {
    let mut reasons = Vec::new();
    let mut note = |reason| {
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    };
    if text.bytes().all(|byte| (b' '..=b'~').contains(&byte)) {
        return (text.to_owned(), reasons);
    }
    let mut out = String::with_capacity(text.len());
    let mut base_is_simple = true;
    for character in text.chars() {
        if must_escape(character) {
            note(Approximation::Glyph);
            out.push(MARK);
            continue;
        }
        if is_right_to_left(character) {
            note(Approximation::RightToLeft);
        }
        if is_inherited_mark(character) {
            if !base_is_simple {
                note(Approximation::CombiningMark);
            }
        } else if is_script_mark(character) {
            note(Approximation::CombiningMark);
        } else {
            base_is_simple = is_simple_script(character);
        }
        out.push(character);
    }
    (out, reasons)
}

/// Whether `character` lies in one of `ranges`, each inclusive.
fn in_ranges(character: char, ranges: &[(u32, u32)]) -> bool {
    let code = u32::from(character);
    ranges
        .iter()
        .any(|&(first, last)| first <= code && code <= last)
}

/// Whether `character` is right-to-left: in the blocks of Hebrew, Arabic, Syriac, Thaana, NKo,
/// Samaritan, Mandaic and the other right-to-left scripts, and their presentation forms.
fn is_right_to_left(character: char) -> bool {
    in_ranges(character, limits::RIGHT_TO_LEFT)
}

/// Whether `character` is a combining mark of Script Inherited or Common: the combining
/// diacritical marks, their extensions and supplement, those for symbols, the half marks and
/// the variation selectors.
fn is_inherited_mark(character: char) -> bool {
    in_ranges(character, limits::INHERITED_MARKS)
}

/// Whether `character` is a combining mark of a script other than Latin, Greek, Cyrillic,
/// Common and Inherited: the vowel signs and marks of the Indic, South-East Asian and other
/// scripts that build syllables from them, and the Hebrew and Arabic points.
fn is_script_mark(character: char) -> bool {
    in_ranges(character, limits::SCRIPT_MARKS)
}

/// Whether `character` is of Script Latin, Greek, Cyrillic or Common, by block: a base a
/// mark of Script Inherited may follow without the value being marked (UX-066).
fn is_simple_script(character: char) -> bool {
    in_ranges(character, limits::SIMPLE_SCRIPTS)
}

/// `text`, when it parses whole as an absolute `http` or `https` URL (SEC-032): the scheme,
/// `://`, a host, and no white space, control or format character anywhere, nor the mark that
/// stands for one: what stood there is not known. One that [`is_long_link`] is none.
#[must_use]
pub fn link(text: &str) -> Option<&str> {
    (is_short(text) && is_address(text)).then_some(text)
}

/// Whether `text` is a web address as [`link`] has it, but longer than one that is opened
/// (SEC-032).
#[must_use]
pub fn is_long_link(text: &str) -> bool {
    !is_short(text) && is_address(text)
}

fn is_address(text: &str) -> bool {
    let Some(rest) = after_scheme(text) else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let is_clean = |c: char| !c.is_whitespace() && !must_escape(c) && c != MARK;
    !host.is_empty() && text.chars().all(is_clean)
}

/// Why the address of [`is_long_link`] is not opened.
#[must_use]
pub fn long_link_words() -> String {
    tr!(
        "This web address is longer than {most} characters, so it is not opened from here.",
        most = crate::dates::number(limits::LINK_CHARACTERS)
    )
}

fn is_short(text: &str) -> bool {
    text.chars().nth(limits::LINK_CHARACTERS).is_none()
}

/// What stands behind the scheme of a web address.
fn after_scheme(text: &str) -> Option<&str> {
    let schemes = [crate::wire!("https"), crate::wire!("http")];
    schemes.into_iter().find_map(|scheme| {
        let begins = text.get(..scheme.len())?.eq_ignore_ascii_case(scheme);
        let rest = text.get(scheme.len()..).filter(|_| begins)?;
        rest.strip_prefix("://")
    })
}

/// `digits`, an optional sign and decimal digits, grouped by threes from the right with the
/// locale's separator when `grouping` is on (UX-212, ARC-094). No port reports the locale's
/// separator yet, so it is the comma of English.
fn group(digits: &str, grouping: bool) -> String {
    if !grouping {
        return digits.to_owned();
    }
    let (sign, digits) = match digits.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", digits),
    };
    let count = digits.len();
    let mut out = String::from(sign);
    for (index, digit) in digits.chars().enumerate() {
        let left = count.saturating_sub(index);
        if index > 0 && left.is_multiple_of(DIGIT_GROUP) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// An integer as full 64-bit decimal digits (FS-024), grouped when `number_grouping` is on.
#[must_use]
pub fn integer_text(number: i64, settings: &DisplaySettings) -> String {
    group(&editor::format_integer(number), settings.number_grouping)
}

/// `number` with every digit it has, and never written as an integer is: `36.0`, `-0.0`.
#[must_use]
pub fn exact_double(number: f64) -> String {
    let mut text = editor::format_double(number);
    if !text.contains(|character: char| character == '.' || character.is_ascii_alphabetic()) {
        text.push_str(".0");
    }
    text
}

/// A double, and whether the text shows it exactly (FS-024, UX-212): as stored, the shortest
/// text that reads back to it, always with a decimal point or an exponent (`42.0`, `-0.0`,
/// `1e+21`); NaN and the infinities by name; with fixed fraction digits, rounded, which may
/// not be exact.
#[must_use]
pub fn double_text(number: f64, settings: &DisplaySettings) -> (String, bool) {
    if !number.is_finite() {
        return (editor::format_double(number), true);
    }
    let (text, exact) = match settings.fraction_digits {
        FractionDigits::AsStored => (exact_double(number), true),
        FractionDigits::Fixed(digits) => {
            let digits = usize::from(digits.min(limits::FRACTION_DIGITS_MAX));
            let text = format!("{number:.digits$}");
            let exact = text
                .parse::<f64>()
                .is_ok_and(|read| same_double(read, number));
            (text, exact)
        }
    };
    // Grouping applies to the digits before the point or the exponent.
    let split = text
        .find(|character: char| character == '.' || character.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (whole, rest) = text.split_at(split);
    (
        format!("{}{rest}", group(whole, settings.number_grouping)),
        exact,
    )
}

/// The offset in minutes a timestamp is shown in: the system's at that instant when the
/// setting follows it and the system reports one, otherwise none (UTC).
fn offset_of(time: Timestamp, cx: &ShowContext<'_>) -> Option<i32> {
    match cx.settings.time_zone {
        TimeZone::Utc => None,
        TimeZone::System => cx.system.and_then(|system| {
            system
                .offset_minutes(UtcTime::from_millis_since_epoch(
                    time.seconds().saturating_mul(MILLIS_PER_SECOND),
                ))
                .filter(|offset| *offset != 0)
        }),
    }
}

/// The fields of a timestamp in the zone it is shown in.
struct Civil {
    year: i64,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    micros: u32,
    offset: Option<i32>,
}

fn civil(time: Timestamp, offset: Option<i32>) -> Civil {
    let shift = i64::from(offset.unwrap_or(0)).saturating_mul(MINUTE_SECONDS);
    let seconds = time.seconds().saturating_add(shift);
    let at = UtcTime::from_millis_since_epoch(seconds.saturating_mul(MILLIS_PER_SECOND)).to_civil();
    Civil {
        year: at.year,
        month: at.month,
        day: at.day,
        hour: at.hour,
        minute: at.minute,
        second: at.second,
        micros: time.nanos() / NANOS_PER_MICRO,
        offset,
    }
}

/// An offset as ISO 8601 writes it: `Z`, or `+01:00`.
fn iso_offset(offset: Option<i32>) -> String {
    match offset {
        // ISO 8601's designator of UTC: a letter of its syntax, not a word.
        None => char::from(b'Z').to_string(),
        Some(minutes) => {
            let sign = if minutes < 0 { '-' } else { '+' };
            let minutes = i64::from(minutes).saturating_abs();
            let hour = minutes.div_euclid(MINUTE_SECONDS);
            let minute = minutes.rem_euclid(MINUTE_SECONDS);
            format!("{sign}{hour:02}:{minute:02}")
        }
    }
}

/// A timestamp to the microsecond in the display time zone, as `appearance.timestamp_format`
/// says, and whether the text shows it exactly (FS-024, UX-212).
#[must_use]
pub fn timestamp_text(time: Timestamp, cx: &ShowContext<'_>) -> (String, bool) {
    let at = civil(time, offset_of(time, cx));
    let date = format!("{:04}-{:02}-{:02}", at.year, at.month, at.day);
    let clock = format!(
        "{:02}:{:02}:{:02}.{:06}",
        at.hour, at.minute, at.second, at.micros
    );
    match cx.settings.timestamp_format {
        // ISO 8601's separator of the date and the time is the letter `T`, part of its syntax.
        TimestampFormat::Iso8601 => (
            format!("{date}{}{clock}{}", char::from(b'T'), iso_offset(at.offset)),
            true,
        ),
        // No port reports the locale's form of a date yet: the locale's form is the ISO date
        // and the 24-hour time with the zone named as the interface names it.
        TimestampFormat::Locale => (format!("{date} {clock} {}", dates::zone(at.offset)), true),
        TimestampFormat::Custom => {
            let pattern = if cx.settings.timestamp_pattern.is_empty() {
                DEFAULT_TIMESTAMP_PATTERN
            } else {
                cx.settings.timestamp_pattern.as_bytes()
            };
            pattern_text(&at, pattern)
        }
    }
}

/// Which fields a pattern wrote.
#[derive(Default)]
struct Written {
    year: bool,
    month: bool,
    day: bool,
    hour: bool,
    minute: bool,
    second: bool,
    millis: bool,
    micros: bool,
}

/// A timestamp written by a pattern of UX-212, and whether it shows the time exactly: every
/// field down to the finest the value uses.
fn pattern_text(at: &Civil, pattern: &[u8]) -> (String, bool) {
    let mut out = Vec::<u8>::with_capacity(pattern.len());
    let mut written = Written::default();
    let mut rest = pattern;
    let field = |out: &mut Vec<u8>, value: String| out.extend_from_slice(value.as_bytes());
    while let Some((&first, after)) = rest.split_first() {
        let run = rest.iter().take_while(|byte| **byte == first).count();
        let mut consumed = run;
        match (first, run) {
            (b'y', YEAR_DIGITS) => {
                field(&mut out, format!("{:04}", at.year));
                written.year = true;
            }
            (b'M', FIELD_DIGITS) => {
                field(&mut out, format!("{:02}", at.month));
                written.month = true;
            }
            (b'd', FIELD_DIGITS) => {
                field(&mut out, format!("{:02}", at.day));
                written.day = true;
            }
            (b'H', FIELD_DIGITS) => {
                field(&mut out, format!("{:02}", at.hour));
                written.hour = true;
            }
            (b'm', FIELD_DIGITS) => {
                field(&mut out, format!("{:02}", at.minute));
                written.minute = true;
            }
            (b's', FIELD_DIGITS) => {
                field(&mut out, format!("{:02}", at.second));
                written.second = true;
            }
            (b'S', MICRO_DIGITS) => {
                field(&mut out, format!("{:06}", at.micros));
                written.micros = true;
            }
            (b'S', MILLI_DIGITS) => {
                field(&mut out, format!("{:03}", at.micros / MICROS_PER_MILLI));
                written.millis = true;
            }
            (b'X', OFFSET_LETTERS) => field(&mut out, iso_offset(at.offset)),
            (b'\'', _) => {
                // Quoted text, up to the next quote; two quotes write one.
                consumed = 1;
                let mut inner = after;
                loop {
                    match inner.split_first() {
                        None => break,
                        Some((b'\'', next)) => {
                            consumed = consumed.saturating_add(1);
                            if next.first() == Some(&b'\'') {
                                out.push(b'\'');
                                consumed = consumed.saturating_add(1);
                                inner = next.get(1..).unwrap_or_default();
                            } else {
                                break;
                            }
                        }
                        Some((byte, next)) => {
                            out.push(*byte);
                            consumed = consumed.saturating_add(1);
                            inner = next;
                        }
                    }
                }
            }
            _ => out.extend(rest.iter().take(run)),
        }
        rest = rest.get(consumed..).unwrap_or_default();
    }
    let finest_needed = if !at.micros.is_multiple_of(MICROS_PER_MILLI) {
        written.micros
    } else if at.micros != 0 {
        written.micros || written.millis
    } else if at.second != 0 {
        written.second
    } else {
        true
    };
    let exact = written.year
        && written.month
        && written.day
        && written.hour
        && written.minute
        && (written.second || (at.second == 0 && at.micros == 0))
        && finest_needed;
    (String::from_utf8_lossy(&out).into_owned(), exact)
}

/// Bytes as their length and a hexadecimal preview of the first 16 (FS-024).
#[must_use]
pub fn bytes_text(bytes: &[u8]) -> String {
    let head = bytes.get(..HEX_PREVIEW_BYTES).unwrap_or(bytes);
    let mut hex = editor::format_bytes_hex(head);
    if bytes.len() > HEX_PREVIEW_BYTES {
        hex.push(ELLIPSIS);
    }
    tr!(
        one: "{count} byte: {hex}",
        other: "{count} bytes: {hex}",
        count = bytes.len(),
        hex = hex,
    )
}

/// A geopoint as latitude and longitude, in the format of `appearance.geopoint_format`, and
/// whether the text shows it exactly (FS-024).
#[must_use]
pub fn geopoint_text(point: GeoPoint, settings: &DisplaySettings) -> (String, bool) {
    match settings.geopoint_format {
        GeopointFormat::Decimal => (
            format!(
                "{}, {}",
                editor::format_double(point.latitude),
                editor::format_double(point.longitude)
            ),
            true,
        ),
        GeopointFormat::DegreesMinutesSeconds => {
            let (latitude, exact_latitude) = arc(point.latitude, true);
            let (longitude, exact_longitude) = arc(point.longitude, false);
            (
                format!("{latitude}, {longitude}"),
                exact_latitude && exact_longitude,
            )
        }
    }
}

/// One coordinate in degrees, minutes and seconds, with its hemisphere, and whether it reads
/// back to the same double.
fn arc(degrees: f64, latitude: bool) -> (String, bool) {
    if !degrees.is_finite() {
        return (editor::format_double(degrees), true);
    }
    let whole = degrees.abs().trunc();
    let minutes_all = (degrees.abs() - whole) * ARC_MINUTES;
    let minutes = minutes_all.trunc();
    let seconds = (minutes_all - minutes) * ARC_MINUTES;
    let seconds_text = format!("{seconds:.3}");
    let read = seconds_text.parse::<f64>().unwrap_or(f64::NAN);
    let back = whole + minutes / ARC_MINUTES + read / (ARC_MINUTES * ARC_MINUTES);
    let exact = same_double(back, degrees.abs());
    let degrees_text = format!("{whole:.0}");
    let minutes_text = format!("{minutes:.0}");
    let text = match (latitude, degrees.is_sign_negative()) {
        (true, false) => tr!(
            "{degrees}° {minutes}′ {seconds}″ N",
            degrees = degrees_text,
            minutes = minutes_text,
            seconds = seconds_text
        ),
        (true, true) => tr!(
            "{degrees}° {minutes}′ {seconds}″ S",
            degrees = degrees_text,
            minutes = minutes_text,
            seconds = seconds_text
        ),
        (false, false) => tr!(
            "{degrees}° {minutes}′ {seconds}″ E",
            degrees = degrees_text,
            minutes = minutes_text,
            seconds = seconds_text
        ),
        (false, true) => tr!(
            "{degrees}° {minutes}′ {seconds}″ W",
            degrees = degrees_text,
            minutes = minutes_text,
            seconds = seconds_text
        ),
    };
    (text, exact)
}

/// A vector as its dimension count and its first 8 values (FS-025).
#[must_use]
pub fn vector_text(values: &[f64]) -> String {
    let head = values.get(..VECTOR_PREVIEW).unwrap_or(values);
    let mut shown = head
        .iter()
        .map(|value| editor::format_double(*value))
        .collect::<Vec<_>>()
        .join(", ");
    if values.len() > VECTOR_PREVIEW {
        shown.push_str(", ");
        shown.push(ELLIPSIS);
    }
    tr!(
        one: "{count} dimension: [{values}]",
        other: "{count} dimensions: [{values}]",
        count = values.len(),
        values = shown,
    )
}

/// A one-line preview being written: it stops growing once it is longer than a cell can show,
/// while counting how long the whole would be no further than that.
#[derive(Default)]
struct Preview {
    text: String,
    full_chars: usize,
    reasons: Vec<Approximation>,
}

impl Preview {
    fn full(&self) -> bool {
        self.full_chars > SHOWN_CHARACTERS
    }

    fn push(&mut self, text: &str) {
        if self.full() {
            return;
        }
        self.full_chars = self.full_chars.saturating_add(text.chars().count());
        self.text.push_str(text);
    }

    fn inert(&mut self, text: &str) {
        let (clean, reasons) = inert(text);
        for reason in reasons {
            if !self.reasons.contains(&reason) {
                self.reasons.push(reason);
            }
        }
        self.push(&clean);
    }
}

/// `[value, …]` (UX-204).
fn preview_array(items: &[Value], cx: &ShowContext<'_>, out: &mut Preview) {
    out.push("[");
    for (index, item) in items.iter().enumerate() {
        if out.full() {
            break;
        }
        if index > 0 {
            out.push(", ");
        }
        preview_value(item, cx, out);
    }
    out.push("]");
}

/// `{key: value, …}` (UX-204).
fn preview_map(map: &Map, cx: &ShowContext<'_>, out: &mut Preview) {
    out.push("{");
    for (index, (name, value)) in map.iter().enumerate() {
        if out.full() {
            break;
        }
        if index > 0 {
            out.push(", ");
        }
        out.inert(name);
        out.push(": ");
        preview_value(value, cx, out);
    }
    out.push("}");
}

/// One entry of a preview: a string in quotes, a container as its own preview, anything else
/// as its cell shows it.
fn preview_value(value: &Value, cx: &ShowContext<'_>, out: &mut Preview) {
    match value {
        Value::String(text) => {
            out.push("\"");
            out.inert(text);
            out.push("\"");
        }
        Value::Array(items) => preview_array(items, cx, out),
        Value::Map(map) => preview_map(map, cx, out),
        other => {
            let shown = show(Some(other), cx);
            for reason in shown.approximate {
                if !out.reasons.contains(&reason) {
                    out.reasons.push(reason);
                }
            }
            out.push(&shown.text);
        }
    }
}
