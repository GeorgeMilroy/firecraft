//! The limits of a write by edition (KC-036, KC-486, KC-487, KC-511, KC-517, KC-518), the size of
//! a document (FS-028), the ranges of FS-081, and the validation of FS-093 (ARC-054).

use std::fmt;

use crate::error::{Category, Error, ErrorCode};
use crate::literal::StaticText;

use super::field::{FieldNameRule, FieldPath, check_field_name};
use super::id::{IdRule, check_id};
use super::path::{DatabaseName, DocumentPath, PathRule};
use super::value::{GeoPoint, Map, Value};

/// The longest document ID, collection ID, field name or map key, in bytes of UTF-8 (KC-482,
/// KC-517).
pub const MAX_NAME_BYTES: usize = 1_500;

/// The longest field path (KC-480), in bytes as [`FieldPath::byte_len`] measures it: the UTF-8
/// bytes of its names and one byte for each separator, without the backticks and backslashes of
/// its quoted form, so that every valid field name is a valid path of one segment.
pub const MAX_FIELD_PATH_BYTES: usize = 1_500;

/// The most violations [`validate_write`] lists; those beyond are counted, not kept (FS-093).
pub const MAX_VIOLATIONS: usize = 100;

/// The longest document name, 6 KiB, measured on the full resource name until KC-615 is
/// settled (FS-093).
pub const MAX_DOCUMENT_NAME_BYTES: usize = 6 * 1_024;

/// The most nested collections in a path (KC-517).
pub const MAX_COLLECTION_DEPTH: usize = 100;

/// The most levels of maps and arrays, a top-level field's map or array being level 1 (FS-083,
/// KC-487).
pub const MAX_NESTING: usize = 20;

const MIB: u64 = 1_024 * 1_024;

/// The code of a value outside its range or above its size (FS-081).
const VALUE_OUT_OF_RANGE: ErrorCode = crate::error_code!("firestore.value_out_of_range");

/// The code of any other broken rule of a write (FS-093).
pub const WRITE_INVALID: ErrorCode = crate::error_code!("firestore.write_invalid");

/// The code of a commit above its size (JOB-261).
pub const TOO_MANY_ITEMS: ErrorCode = crate::error_code!("command.too_many_items");

/// A database's edition, which decides its limits (KC-040, KC-486). An edition that is not
/// known is Standard (FS-004, FS-093), which [`Edition::default`] gives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Edition {
    /// Standard edition.
    #[default]
    Standard,
    /// Enterprise edition.
    Enterprise,
}

impl Edition {
    /// The largest document: 1 MiB on Standard, 16 MiB on Enterprise (KC-036, KC-486).
    #[must_use]
    pub const fn max_document_bytes(self) -> u64 {
        match self {
            Self::Standard => MIB,
            Self::Enterprise => 16 * MIB,
        }
    }

    /// The largest string or bytes value: 1,048,487 bytes on Standard, 16 MiB minus 89 bytes on
    /// Enterprise (KC-518).
    #[must_use]
    pub const fn max_value_bytes(self) -> u64 {
        match self {
            Self::Standard => MIB - 89,
            Self::Enterprise => 16 * MIB - 89,
        }
    }

    /// The largest sum of the sizes of the documents of one commit: 8 MiB on Standard, a margin
    /// under the 10 MiB a commit may change with its index entries (KC-031, KC-516), and 16 MiB
    /// on Enterprise, under its 18 MiB request (FS-093, JOB-261).
    #[must_use]
    pub const fn max_commit_bytes(self) -> u64 {
        match self {
            Self::Standard => 8 * MIB,
            Self::Enterprise => 16 * MIB,
        }
    }

    /// Whether an array may hold an array directly: on Enterprise only (KC-486, FS-083).
    #[must_use]
    pub const fn allows_array_in_array(self) -> bool {
        matches!(self, Self::Enterprise)
    }
}

/// The size of a string as KC-511 counts it: its UTF-8 bytes plus 1.
fn text_size(text: &str) -> u64 {
    u64::try_from(text.len())
        .unwrap_or(u64::MAX)
        .saturating_add(1)
}

/// The size of a document name as KC-511 counts it: each collection ID and document ID of the
/// path as a string, plus 16. Every ID is counted as a string: an integer ID (8 bytes) comes only
/// from Datastore, which FireCraft does not open.
#[must_use]
pub fn document_name_size(path: &DocumentPath) -> u64 {
    path.segments().iter().fold(16_u64, |sum, segment| {
        sum.saturating_add(text_size(segment))
    })
}

/// The size of a value as KC-511 counts it: null and boolean 1, integer, double and timestamp
/// 8, geopoint 16, a string its UTF-8 bytes plus 1, bytes their length, a reference the size
/// of its target's document name, an array the sum of its values, a vector 8 per dimension,
/// and a map the sum of its field names and values only, without 32 bytes of its own (FS-028;
/// whether Google adds them is KC-512, still Open, hence the size is labeled an estimate).
#[must_use]
pub fn value_size(value: &Value) -> u64 {
    match value {
        Value::Null | Value::Boolean(_) => 1,
        Value::Integer(_) | Value::Double(_) | Value::Timestamp(_) => 8,
        Value::GeoPoint(_) => 16,
        Value::String(text) => text_size(text),
        Value::Bytes(bytes) => u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        Value::Reference(reference) => document_name_size(&reference.path),
        Value::Array(items) => items
            .iter()
            .fold(0_u64, |sum, item| sum.saturating_add(value_size(item))),
        Value::Vector(values) => u64::try_from(values.len())
            .unwrap_or(u64::MAX)
            .saturating_mul(8),
        Value::Map(map) => fields_size(map),
    }
}

fn fields_size(fields: &Map) -> u64 {
    fields.iter().fold(0_u64, |sum, (name, value)| {
        sum.saturating_add(text_size(name))
            .saturating_add(value_size(value))
    })
}

/// The size of a document as KC-511 and FS-028 count it: its name, each field's name and value,
/// and 32 bytes.
#[must_use]
pub fn document_size(path: &DocumentPath, fields: &Map) -> u64 {
    document_name_size(path)
        .saturating_add(fields_size(fields))
        .saturating_add(32)
}

/// A range of FS-081 that a value is outside, or a size of KC-518 it is above.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RangeRule {
    /// An integer outside −2⁶³ to 2⁶³−1.
    Integer,
    /// A timestamp outside 0001-01-01T00:00:00Z to 9999-12-31T23:59:59.999999Z.
    Timestamp,
    /// A latitude outside −90 to 90.
    Latitude,
    /// A longitude outside −180 to 180.
    Longitude,
    /// A string of more bytes than its edition allows.
    StringSize {
        /// The limit, in bytes.
        limit: u64,
    },
    /// Bytes more than its edition allows.
    BytesSize {
        /// The limit, in bytes.
        limit: u64,
    },
}

impl RangeRule {
    /// The rule's stable name, for a fact.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::Integer => crate::text!("integer_range"),
            Self::Timestamp => crate::text!("timestamp_range"),
            Self::Latitude => crate::text!("latitude_range"),
            Self::Longitude => crate::text!("longitude_range"),
            Self::StringSize { .. } => crate::text!("string_size"),
            Self::BytesSize { .. } => crate::text!("bytes_size"),
        }
    }
}

/// `InvalidInput` with `firestore.value_out_of_range` (FS-081): the fact `rule`, and the range
/// (`minimum`, `maximum`) or the limit in bytes (`limit`). No value.
#[must_use]
pub fn out_of_range(rule: RangeRule) -> Error {
    let error = Error::new(Category::InvalidInput, VALUE_OUT_OF_RANGE)
        .with_fact(crate::text!("rule"), rule.name());
    match rule {
        RangeRule::Integer => error
            .with_fact(crate::text!("minimum"), i64::MIN)
            .with_fact(crate::text!("maximum"), i64::MAX),
        RangeRule::Timestamp => error
            .with_fact(
                crate::text!("minimum"),
                crate::text!("0001-01-01T00:00:00Z"),
            )
            .with_fact(
                crate::text!("maximum"),
                crate::text!("9999-12-31T23:59:59.999999Z"),
            ),
        RangeRule::Latitude => error
            .with_fact(crate::text!("minimum"), -90_i64)
            .with_fact(crate::text!("maximum"), 90_i64),
        RangeRule::Longitude => error
            .with_fact(crate::text!("minimum"), -180_i64)
            .with_fact(crate::text!("maximum"), 180_i64),
        RangeRule::StringSize { limit } | RangeRule::BytesSize { limit } => {
            error.with_fact(crate::text!("limit"), limit)
        }
    }
}

/// Checks a geopoint's coordinates against FS-081. NaN is outside every range.
///
/// # Errors
///
/// [`RangeRule::Latitude`] or [`RangeRule::Longitude`].
pub fn check_geopoint(point: GeoPoint) -> Result<(), RangeRule> {
    if !(-90.0..=90.0).contains(&point.latitude) {
        Err(RangeRule::Latitude)
    } else if !(-180.0..=180.0).contains(&point.longitude) {
        Err(RangeRule::Longitude)
    } else {
        Ok(())
    }
}

/// Where a violation is: the document, or a field. A violation inside an array is placed at the
/// array's field, since a change inside an array sends the whole array (FS-087).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// The document as a whole: its path, its name or its size.
    Document,
    /// A field, by its path.
    Field(FieldPath),
}

/// A rule of FS-093 that a write breaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WriteRule {
    /// The document is larger than its edition allows (FS-028).
    DocumentTooLarge {
        /// The computed size, in bytes.
        size: u64,
        /// The limit, in bytes.
        limit: u64,
    },
    /// A value outside its range or above its size (FS-081): `firestore.value_out_of_range`.
    OutOfRange(RangeRule),
    /// Maps and arrays nested deeper than 20 levels (FS-083).
    TooDeep {
        /// The level reached.
        level: usize,
    },
    /// An array directly inside an array, on Standard edition (FS-083).
    ArrayInArray,
    /// A field name breaks KC-482.
    FieldName(FieldNameRule),
    /// A field path longer than 1,500 bytes (KC-480), measured as [`FieldPath::byte_len`] says.
    FieldPathTooLong {
        /// Its length, in bytes.
        bytes: usize,
    },
    /// A segment of the document's path breaks KC-517, or its name breaks a limit.
    Path {
        /// The rule.
        rule: PathRule,
        /// The segment, from 1, or 0 for the whole path.
        segment: usize,
    },
    /// A segment of a reference's target breaks KC-517 (FS-081).
    Reference {
        /// The rule.
        rule: IdRule,
        /// The segment, from 1.
        segment: usize,
    },
}

impl WriteRule {
    /// The rule's stable name, for a fact.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::DocumentTooLarge { .. } => crate::text!("document_too_large"),
            Self::OutOfRange(rule) => rule.name(),
            Self::TooDeep { .. } => crate::text!("nesting_too_deep"),
            Self::ArrayInArray => crate::text!("array_in_array"),
            Self::FieldName(rule) => rule.name(),
            Self::FieldPathTooLong { .. } => crate::text!("field_path_too_long"),
            Self::Path { rule, .. } => rule.name(),
            Self::Reference { .. } => crate::text!("reference_invalid"),
        }
    }
}

/// One violation of a write: where, and which rule.
///
/// The place holds a field path, which is the document's data: it is for the screen that shows
/// the violation under its field, never for an error's facts ([`Violation::to_error`] keeps only
/// the rule, numbers and the depth of the path).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Violation {
    /// Where.
    pub place: Place,
    /// Which rule.
    pub rule: WriteRule,
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document => f.write_str("document"),
            Self::Field(_) => f.write_str("field"),
        }
    }
}

impl Violation {
    /// The error of this violation: `firestore.value_out_of_range` for a value outside its range
    /// or above its size (FS-081), `firestore.write_invalid` for any other (FS-093), both
    /// `InvalidInput`. Its facts are `rule`, `place` (`document` or `field`), `depth` (the
    /// number of segments of the field path, for a field) and the rule's numbers; never a
    /// name, a path or a value (SEC-091).
    #[must_use]
    pub fn to_error(&self) -> Error {
        let error = match self.rule {
            WriteRule::OutOfRange(range) => out_of_range(range),
            rule => Error::new(Category::InvalidInput, WRITE_INVALID)
                .with_fact(crate::text!("rule"), rule.name()),
        };
        let error = match &self.place {
            Place::Document => error.with_fact(crate::text!("place"), crate::text!("document")),
            Place::Field(path) => error
                .with_fact(crate::text!("place"), crate::text!("field"))
                .with_fact(crate::text!("depth"), path.segments().len()),
        };
        match self.rule {
            WriteRule::DocumentTooLarge { size, limit } => error
                .with_fact(crate::text!("size"), size)
                .with_fact(crate::text!("limit"), limit),
            WriteRule::TooDeep { level } => error
                .with_fact(crate::text!("level"), level)
                .with_fact(crate::text!("limit"), MAX_NESTING),
            WriteRule::FieldPathTooLong { bytes } => error
                .with_fact(crate::text!("size"), bytes)
                .with_fact(crate::text!("limit"), MAX_FIELD_PATH_BYTES),
            WriteRule::Path { segment, .. } | WriteRule::Reference { segment, .. } => {
                error.with_fact(crate::text!("segment"), segment)
            }
            WriteRule::OutOfRange(_) | WriteRule::ArrayInArray | WriteRule::FieldName(_) => error,
        }
    }
}

/// The violations of one write (FS-093): the first [`MAX_VIOLATIONS`] in the order of the
/// document's fields, and how many more there are, which are counted and not kept, so that a
/// document with a violation in every field costs no more than its own size to judge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Violations {
    listed: Vec<Violation>,
    unlisted: usize,
}

impl Violations {
    /// The violations listed, at most [`MAX_VIOLATIONS`], in the order of the document's fields.
    #[must_use]
    pub fn listed(&self) -> &[Violation] {
        &self.listed
    }

    /// How many violations there are beyond those listed.
    #[must_use]
    pub const fn unlisted(&self) -> usize {
        self.unlisted
    }

    /// How many violations there are in all, listed or not.
    #[must_use]
    pub const fn total(&self) -> usize {
        self.listed.len().saturating_add(self.unlisted)
    }

    /// Whether there is none: the write may be sent.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.listed.is_empty() && self.unlisted == 0
    }

    /// The violations listed, taken out.
    #[must_use]
    pub fn into_listed(self) -> Vec<Violation> {
        self.listed
    }

    /// Whether [`MAX_VIOLATIONS`] are listed already: any further one is only counted.
    const fn is_full(&self) -> bool {
        self.listed.len() >= MAX_VIOLATIONS
    }

    fn count_unlisted(&mut self) {
        self.unlisted = self.unlisted.saturating_add(1);
    }

    fn push(&mut self, place: Place, rule: WriteRule) {
        if self.is_full() {
            self.count_unlisted();
        } else {
            self.listed.push(Violation { place, rule });
        }
    }
}

/// The walk of one document's fields. The path of the field being judged is kept as a stack of
/// borrowed names and its measure; a [`FieldPath`] is built only when a violation is recorded,
/// and at most [`MAX_VIOLATIONS`] times.
struct Walk<'a> {
    edition: Edition,
    violations: Violations,
    names: Vec<&'a str>,
}

impl<'a> Walk<'a> {
    /// The path of the field being judged.
    fn here(&self) -> Place {
        FieldPath::new(self.names.iter().map(|name| (*name).to_owned()).collect())
            .map_or(Place::Document, Place::Field)
    }

    /// Records a violation at the field being judged.
    fn push_here(&mut self, rule: WriteRule) {
        // The place is built only for a violation that is listed.
        if self.violations.is_full() {
            self.violations.count_unlisted();
        } else {
            let place = self.here();
            self.violations.push(place, rule);
        }
    }

    /// Judges the fields of a map at `level` (0 for the document's own fields), whose path
    /// measures `measure` bytes (0 for the document).
    fn fields(&mut self, map: &'a Map, level: usize, measure: usize) {
        for (name, value) in map {
            if name.is_empty() {
                // An empty name has no field path: the violation is placed at the map.
                self.push_here(WriteRule::FieldName(FieldNameRule::Empty));
                continue;
            }
            let measure = if self.names.is_empty() {
                name.len()
            } else {
                measure.saturating_add(1).saturating_add(name.len())
            };
            self.names.push(name);
            match check_field_name(name) {
                // A name too long is named once, by its own rule, and nothing beneath it is
                // judged: every path below it is too long as well.
                Err(FieldNameRule::TooLong) => {
                    self.push_here(WriteRule::FieldName(FieldNameRule::TooLong));
                }
                _ if measure > MAX_FIELD_PATH_BYTES => {
                    self.push_here(WriteRule::FieldPathTooLong { bytes: measure });
                }
                checked => {
                    if let Err(rule) = checked {
                        self.push_here(WriteRule::FieldName(rule));
                    }
                    self.value(value, level, false, measure);
                }
            }
            self.names.pop();
        }
    }

    /// Judges `value` of the field being judged, inside containers up to `level`, directly
    /// inside an array when `in_array`. A value FireCraft does not edit (FS-094) is not judged:
    /// its bytes count toward the document's size, and nothing else of it.
    fn value(&mut self, value: &'a Value, level: usize, in_array: bool, measure: usize) {
        if value.is_read_only() {
            return;
        }
        let limit = self.edition.max_value_bytes();
        match value {
            Value::String(text) => {
                if u64::try_from(text.len()).unwrap_or(u64::MAX) > limit {
                    self.push_here(WriteRule::OutOfRange(RangeRule::StringSize { limit }));
                }
            }
            Value::Bytes(bytes) => {
                if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
                    self.push_here(WriteRule::OutOfRange(RangeRule::BytesSize { limit }));
                }
            }
            Value::GeoPoint(point) => {
                if let Err(rule) = check_geopoint(*point) {
                    self.push_here(WriteRule::OutOfRange(rule));
                }
            }
            Value::Reference(reference) => {
                let broken =
                    reference
                        .path
                        .segments()
                        .iter()
                        .enumerate()
                        .find_map(|(index, segment)| {
                            check_id(segment)
                                .err()
                                .map(|rule| (rule, index.saturating_add(1)))
                        });
                if let Some((rule, segment)) = broken {
                    self.push_here(WriteRule::Reference { rule, segment });
                }
            }
            Value::Array(items) => {
                let level = level.saturating_add(1);
                if in_array && !self.edition.allows_array_in_array() {
                    self.push_here(WriteRule::ArrayInArray);
                }
                if level > MAX_NESTING {
                    self.push_here(WriteRule::TooDeep { level });
                    return;
                }
                for item in items {
                    self.value(item, level, true, measure);
                }
            }
            Value::Map(map) => {
                let level = level.saturating_add(1);
                if level > MAX_NESTING {
                    self.push_here(WriteRule::TooDeep { level });
                    return;
                }
                self.fields(map, level, measure);
            }
            Value::Vector(_)
            | Value::Null
            | Value::Boolean(_)
            | Value::Integer(_)
            | Value::Double(_)
            | Value::Timestamp(_) => {}
        }
    }
}

/// Validates one document's write before it is sent, with the limits of `edition` (FS-093):
/// each ID of its path (KC-517), its resource name in `database` at most 6 KiB and at most 100
/// nested collections, its size (FS-028) against the edition's document size, each field name
/// (KC-482) and field path (KC-480), the size of each string and bytes value (KC-518), the
/// ranges of geopoints and the IDs of references (FS-081), and nesting (FS-083). The violations
/// are returned in the order of the document's fields, at most [`MAX_VIOLATIONS`] of them with
/// the count of the rest; none means the write may be sent.
///
/// A field whose name or path is too long is named once, by the name's rule when the name alone
/// is too long and by the path's otherwise, and what lies beneath it is not judged until it is
/// short enough. A value FireCraft does not edit (FS-094), a vector or a map that holds a name
/// matching `__.*__`, counts toward the document's size and is not otherwise judged: it adds no
/// level of nesting, and its names, arrays and ranges are not looked at, so that a document the
/// server holds is never refused for a value the user cannot change.
///
/// The time taken is linear in the document's size, and the memory beyond the document is that
/// of at most [`MAX_VIOLATIONS`] field paths.
#[must_use]
pub fn validate_write(
    edition: Edition,
    database: &DatabaseName,
    path: &DocumentPath,
    fields: &Map,
) -> Violations {
    let mut walk = Walk {
        edition,
        violations: Violations::default(),
        names: Vec::new(),
    };
    for (index, segment) in path.segments().iter().enumerate() {
        if let Err(rule) = check_id(segment) {
            walk.violations.push(
                Place::Document,
                WriteRule::Path {
                    rule: PathRule::Id(rule),
                    segment: index.saturating_add(1),
                },
            );
        }
    }
    if let Err(error) = path.to_any().check_limits(database) {
        walk.violations.push(
            Place::Document,
            WriteRule::Path {
                rule: error.rule,
                segment: error.segment,
            },
        );
    }
    let size = document_size(path, fields);
    let limit = edition.max_document_bytes();
    if size > limit {
        walk.violations
            .push(Place::Document, WriteRule::DocumentTooLarge { size, limit });
    }
    walk.fields(fields, 0, 0);
    walk.violations
}

/// Checks the sum of the sizes of the documents one commit writes (a delete counting the size
/// of the document as read) against the edition's limit (FS-093, JOB-261), returning the sum.
///
/// # Errors
///
/// `InvalidInput` with `command.too_many_items`, whose facts are `limit` and `given` (both in
/// bytes) and `unit` = `bytes`.
pub fn check_commit_size(
    edition: Edition,
    sizes: impl IntoIterator<Item = u64>,
) -> Result<u64, Error> {
    let given = sizes
        .into_iter()
        .fold(0_u64, |sum, size| sum.saturating_add(size));
    let limit = edition.max_commit_bytes();
    if given > limit {
        return Err(Error::new(Category::InvalidInput, TOO_MANY_ITEMS)
            .with_fact(crate::text!("limit"), limit)
            .with_fact(crate::text!("given"), given)
            .with_fact(crate::text!("unit"), crate::text!("bytes")));
    }
    Ok(given)
}
