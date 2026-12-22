//! Typed JSON: FireCraft's lossless JSON encoding of Firestore values (spec 011, section
//! "Typed JSON"; JOB-040, JOB-041), with the document envelope and the file header, plain JSON
//! (JOB-044), the canonical form and its hash rules (JOB-262), and the text of each type's
//! editor (FS-085).
//!
//! | Firestore type | Typed JSON |
//! | --- | --- |
//! | null, boolean, string | the JSON value |
//! | integer within ±(2⁵³−1) | a JSON number without fraction or exponent |
//! | any other integer | `{"$int": "…"}` |
//! | finite double that is not whole | a JSON number, which then has a fraction or an exponent |
//! | whole double other than −0.0 | `{"$double": 42}` |
//! | −0.0, NaN, ±∞ | `{"$double": "-0"}`, `"NaN"`, `"Infinity"`, `"-Infinity"` |
//! | timestamp | `{"$timestamp": "2026-12-19T10:15:30.123456Z"}` |
//! | geopoint | `{"$geopoint": {"latitude": …, "longitude": …}}` |
//! | reference | `{"$reference": "users/abc"}`, or `{"$reference": {"database": …, "path": …}}` |
//! | bytes | `{"$bytes": "<base64>"}` |
//! | vector | `{"$vector": [0.1, 0.2]}` |
//! | array, map | a JSON array, a JSON object; `{"$map": {…}}` for a map with a name beginning `$` |
//!
//! Two choices the table leaves open are made here. Inside `$geopoint` and `$vector`, where
//! every number is a double, a coordinate is a plain JSON number, whole or not, except −0.0,
//! NaN and the infinities, which are written `{"$double": …}` as anywhere else: a plain `-0`
//! would not survive a JSON tool that treats numbers as doubles (JOB-040's second clause), and
//! NaN and the infinities have no JSON number. And timestamps are always written with six
//! fraction digits, the canonical form's, and read with up to nine, truncated to the
//! microsecond as Firestore stores them (KC-483).
//!
//! References are written relative to "this" database, which every function is told, and with
//! the other database's full name otherwise (JOB-042). A decode failure names the place in the
//! JSON, as [`Step`]s for the screen, and its rule; the [`Error`](crate::Error) it becomes holds the rule and
//! the depth only, never a name or a value (SEC-091).
//!
//! Every reader is bounded twice, whatever limits its caller passes: the JSON is read no deeper
//! than [`MAX_JSON_DEPTH`], and a value is decoded no deeper than
//! [`MAX_VALUE_DEPTH`](crate::firestore::MAX_VALUE_DEPTH), the bound every recursive walk of a
//! value relies on. A reader of a file ([`read_file`], [`read_lines`]) skips one byte-order mark
//! at its start, which some tools write (JOB-041); FireCraft never writes one, and the readers
//! of a bare text ([`read_value`], [`read_document`], the clipboard's) take none.

pub mod base64;
mod canonical;
mod decode;
mod encode;
mod exact;
mod file;
mod over;
mod plain;
pub mod text;

pub use canonical::{HashRule, canonical_document, canonical_value};
pub use decode::{DecodeError, DecodeRule, Step, decode, decode_document, format_json_path};
pub use encode::{encode, encode_document, encode_fields};
pub use exact::is_exact;
pub use file::{
    FORMAT_VERSION, FileError, Header, MAX_JSON_DEPTH, Scope, TypedJsonFile, read_document,
    read_file, read_lines, read_value, write_document, write_file, write_lines, write_value,
};
pub use over::decode_over;
pub use plain::{plain, plain_fields, plain_text};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod properties;
