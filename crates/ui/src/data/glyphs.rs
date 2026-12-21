//! The icons of the data views: one for each value type (FS-023), and the marks of the table's
//! headers and toolbar. They are glyphs of the embedded Lucide font, like [`crate::icons`]; the
//! code points are those its glyph names give in `assets/fonts/Lucide.ttf`, and a test draws
//! each one to prove the font has it.

use egui::{Color32, RichText};
use firecraft_i18n::tr;
use firecraft_model::firestore::Kind;

/// An icon of the data views.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DataIcon {
    /// `circle-slash`: null.
    Null,
    /// `toggle-left`: a boolean.
    Boolean,
    /// `hash`: an integer.
    Integer,
    /// `decimals-arrow-right`: a double.
    Double,
    /// `calendar-clock`: a timestamp.
    Timestamp,
    /// `type`: a string.
    String,
    /// `binary`: bytes.
    Bytes,
    /// `link`: a reference.
    Reference,
    /// `map-pin`: a geopoint.
    GeoPoint,
    /// `brackets`: an array.
    Array,
    /// `braces`: a map.
    Map,
    /// `chart-scatter`: a vector.
    Vector,
    /// `arrow-up`: an ascending sort.
    Ascending,
    /// `arrow-down`: a descending sort.
    Descending,
    /// `pin`: a pinned column.
    Pin,
    /// `maximize-2`: Expand value.
    Expand,
    /// `table`: Show as table.
    Table,
    /// `columns-3`: the column chooser.
    Columns,
    /// `table-columns-split`: a split map column.
    Split,
    /// `case-sensitive`: Match case.
    MatchCase,
    /// `circle-alert`: the mark **Shown approximately** (UX-066).
    Approximate,
}

impl DataIcon {
    /// Every icon, for the test that the font draws each.
    pub const ALL: [Self; 21] = [
        Self::Null,
        Self::Boolean,
        Self::Integer,
        Self::Double,
        Self::Timestamp,
        Self::String,
        Self::Bytes,
        Self::Reference,
        Self::GeoPoint,
        Self::Array,
        Self::Map,
        Self::Vector,
        Self::Ascending,
        Self::Descending,
        Self::Pin,
        Self::Expand,
        Self::Table,
        Self::Columns,
        Self::Split,
        Self::MatchCase,
        Self::Approximate,
    ];

    /// The icon of a value type.
    #[must_use]
    pub const fn of(kind: Kind) -> Self {
        match kind {
            Kind::Null => Self::Null,
            Kind::Boolean => Self::Boolean,
            Kind::Integer => Self::Integer,
            Kind::Double => Self::Double,
            Kind::Timestamp => Self::Timestamp,
            Kind::String => Self::String,
            Kind::Bytes => Self::Bytes,
            Kind::Reference => Self::Reference,
            Kind::GeoPoint => Self::GeoPoint,
            Kind::Array => Self::Array,
            Kind::Map => Self::Map,
            Kind::Vector => Self::Vector,
        }
    }

    /// The glyph in the Lucide font.
    #[must_use]
    pub const fn glyph(self) -> char {
        match self {
            Self::Null => '\u{e402}',
            Self::Boolean => '\u{e18b}',
            Self::Integer => '\u{e0ef}',
            Self::Double => '\u{e65d}',
            Self::Timestamp => '\u{e304}',
            Self::String => '\u{e198}',
            Self::Bytes => '\u{e1f2}',
            Self::Reference => '\u{e102}',
            Self::GeoPoint => '\u{e111}',
            Self::Array => '\u{e443}',
            Self::Map => '\u{e36a}',
            Self::Vector => '\u{e48a}',
            Self::Ascending => '\u{e04a}',
            Self::Descending => '\u{e042}',
            Self::Pin => '\u{e259}',
            Self::Expand => '\u{e113}',
            Self::Table => '\u{e17d}',
            Self::Columns => '\u{e099}',
            Self::Split => '\u{e5c9}',
            Self::MatchCase => '\u{e3d9}',
            Self::Approximate => '\u{e077}',
        }
    }

    /// The icon as text of the given size and color.
    #[must_use]
    pub fn text(self, size: f32, color: Color32) -> RichText {
        RichText::new(self.glyph().to_string())
            .size(size)
            .family(crate::fonts::icons())
            .color(color)
    }
}

/// The name of a value type, as the interface writes it beside its icon and gives it to
/// assistive technology (FS-023, UX-123).
#[must_use]
pub fn type_name(kind: Kind) -> String {
    match kind {
        Kind::Null => tr!(context: "value type", "Null"),
        Kind::Boolean => tr!(context: "value type", "Boolean"),
        Kind::Integer => tr!(context: "value type", "Integer"),
        Kind::Double => tr!(context: "value type", "Double"),
        Kind::Timestamp => tr!(context: "value type", "Timestamp"),
        Kind::String => tr!(context: "value type", "String"),
        Kind::Bytes => tr!(context: "value type", "Bytes"),
        Kind::Reference => tr!(context: "value type", "Reference"),
        Kind::GeoPoint => tr!(context: "value type", "Geopoint"),
        Kind::Array => tr!(context: "value type", "Array"),
        Kind::Map => tr!(context: "value type", "Map"),
        Kind::Vector => tr!(context: "value type", "Vector"),
    }
}

/// Every value type, in the order of KC-489 (UX-202).
pub const KINDS: [Kind; 12] = [
    Kind::Null,
    Kind::Boolean,
    Kind::Integer,
    Kind::Double,
    Kind::Timestamp,
    Kind::String,
    Kind::Bytes,
    Kind::Reference,
    Kind::GeoPoint,
    Kind::Array,
    Kind::Vector,
    Kind::Map,
];
