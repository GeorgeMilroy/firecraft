//! Firestore's values, documents, names and paths, and the limits a write must respect, as pure
//! data and pure functions (layer L0).
//!
//! - [`Value`] holds every value type of KC-035 and the vector of KC-035a; its equality is that
//!   of JOB-040, every NaN equal to every NaN and −0.0 apart from +0.0. A [`Map`] keeps its
//!   fields in the order of their names' UTF-8 bytes, whatever order they were given in.
//! - [`Timestamp`] is a time at the microsecond, the precision Firestore stores (KC-483).
//! - [`DatabaseName`], [`CollectionPath`], [`DocumentPath`] and [`FieldPath`] are the names a
//!   request carries; [`check_id`], [`check_field_name`] and [`check_database_id`] say which
//!   rule a name breaks (KC-517, KC-482, KC-522), and [`generate_document_id`] draws the ID of
//!   FS-080 from the bytes it is handed.
//! - [`Edition`], [`document_size`] and [`validate_write`] are the limits of FS-028, FS-081,
//!   FS-083 and FS-093 (ARC-054).
//! - [`query`] is the query model: the builder's query, its JSON, its checks, its wire form
//!   and the local filter (spec 007, section 5).
//! - [`convert`] is the conversion of a field's type of FS-085.
//! - [`MAX_VALUE_DEPTH`] bounds a value's levels of arrays and maps: every constructor of a
//!   value from outside input keeps it, and every recursive walk of a value relies on it.
//!
//! Everything here may hold a project's data, which no error, fact, log line or `Debug` form
//! may show (SEC-091): every type's `Debug` form names its kind and its size only, and the
//! errors built here carry rules, positions and limits, never a name or a value.
//!
//! The REST form of a value (KC-483) is the Firestore client's: it maps `nullValue` to
//! [`Value::Null`], `integerValue` to [`Value::Integer`] by parsing the decimal string,
//! `doubleValue` to [`Value::Double`], `timestampValue` through [`Timestamp::parse_rfc3339`],
//! `bytesValue` through [`crate::typed_json::base64`], `referenceValue` through
//! [`DatabaseName::split_document_name`], `geoPointValue` to [`GeoPoint`], `arrayValue` and
//! `mapValue` element by element, and a map of exactly `__type__` = `"__vector__"` and `value`
//! (an array of doubles) to [`Value::Vector`] (FS-025).

mod convert;
mod field;
mod id;
mod limits;
mod path;
pub mod query;
mod time;
mod value;

pub use convert::{Conversion, convert};
pub use field::{FieldNameRule, FieldPath, FieldPathError, FieldPathRule, check_field_name};
pub use id::{
    DatabaseIdRule, GENERATED_ID_ALPHABET, GENERATED_ID_LENGTH, IdRule, check_database_id,
    check_id, generate_document_id,
};
pub use limits::{
    Edition, MAX_COLLECTION_DEPTH, MAX_DOCUMENT_NAME_BYTES, MAX_FIELD_PATH_BYTES, MAX_NAME_BYTES,
    MAX_NESTING, MAX_VIOLATIONS, Place, RangeRule, Violation, Violations, WriteRule,
    check_commit_size, check_geopoint, document_name_size, document_size, out_of_range,
    validate_write, value_size,
};
pub use path::{AnyPath, CollectionPath, DatabaseName, DocumentPath, PathError, PathRule};
pub use time::{Timestamp, TimestampError};
pub use value::{
    Document, GeoPoint, Kind, MAX_VALUE_DEPTH, Map, Reference, Value, compare_integer_double,
    same_double,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod properties;
