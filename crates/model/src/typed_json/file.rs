//! The header of JOB-041, Typed JSON files and Typed JSON Lines, read from one buffer.

use std::fmt;

use crate::error::{Category, Error};
use crate::firestore::{DatabaseName, Document, Timestamp, Value};
use crate::json::{self, Limits, Location, Number, ReadError, Style};

use super::decode::{DecodeError, DecodeRule, Step, decode, decode_document, header_time};
use super::encode::{encode, encode_document};

/// The version of Typed JSON this build writes, and the newest it reads (JOB-041).
pub const FORMAT_VERSION: u64 = 1;

/// The deepest JSON every reader of Typed JSON reads, whatever larger limit its caller passes:
/// a text nested deeper is refused with `typed_json.too_deep`, at the place it goes too deep,
/// before any value is built from it. It keeps the recursion of reading, decoding and dropping
/// the JSON within a small stack.
///
/// It is the depth of the deepest Typed JSON this build writes, so that whatever a reader
/// accepts is read back once written: a value of
/// [`MAX_VALUE_DEPTH`](crate::firestore::MAX_VALUE_DEPTH) levels, each map written as
/// `{"$map": …}` (two levels of JSON), whose innermost value is a marker of three levels
/// (`{"$geopoint": {"latitude": {"$double": "NaN"}, …}}`), in a file of three levels around it
/// (the file, its `documents` and the envelope).
pub const MAX_JSON_DEPTH: usize = 2 * crate::firestore::MAX_VALUE_DEPTH + 6;

/// The byte-order mark of UTF-8, which some tools write at the start of a file.
const BYTE_ORDER_MARK: &[u8] = b"\xef\xbb\xbf";

/// `limits` with the depth held to [`MAX_JSON_DEPTH`].
const fn bounded(limits: Limits) -> Limits {
    Limits {
        max_bytes: limits.max_bytes,
        max_depth: if limits.max_depth < MAX_JSON_DEPTH {
            limits.max_depth
        } else {
            MAX_JSON_DEPTH
        },
    }
}

/// A file's bytes without one byte-order mark at their start (JOB-041); FireCraft never writes
/// one. The size limit counts the mark, and a place in the text is counted after it.
fn without_mark(input: &[u8]) -> &[u8] {
    input.strip_prefix(BYTE_ORDER_MARK).unwrap_or(input)
}

/// What an export covered: the collections, and whether their subcollections came too.
#[derive(Clone, PartialEq, Eq)]
pub struct Scope {
    /// The collections, as paths.
    pub collections: Vec<String>,
    /// Whether subcollections were included.
    pub subcollections: bool,
}

impl fmt::Debug for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Scope(<{} collections>)", self.collections.len())
    }
}

/// The header of a Typed JSON file or Typed JSON Lines (JOB-041): `firecraft` (`"export"`),
/// `formatVersion` and `service` (`"firestore"`), which are always written, and the optional
/// `exportedAt`, `readTime` and `scope`. It holds no credential (JOB-043).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// The version of the file; [`FORMAT_VERSION`] for every file this build writes.
    pub format_version: u64,
    /// When the export was written.
    pub exported_at: Option<Timestamp>,
    /// The time the data was read at.
    pub read_time: Option<Timestamp>,
    /// What the export covered.
    pub scope: Option<Scope>,
}

impl Default for Header {
    fn default() -> Self {
        Self {
            format_version: FORMAT_VERSION,
            exported_at: None,
            read_time: None,
            scope: None,
        }
    }
}

/// A Typed JSON file (`.json`): the header's members and `documents`, an array of envelopes. A
/// file of one document, as the document editor saves it (FS-221), has one envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedJsonFile {
    /// The header.
    pub header: Header,
    /// The documents.
    pub documents: Vec<Document>,
}

/// Why a Typed JSON text was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileError {
    /// Not JSON, or beyond the caller's limits; for Typed JSON Lines the location's line is the
    /// line of the file.
    Read(ReadError),
    /// JSON that is not Typed JSON. For Typed JSON Lines, `line` is the line of the file, from 1.
    Decode {
        /// The line of a Typed JSON Lines file, from 1; 1 for any other text.
        line: u64,
        /// The rule and the place.
        error: DecodeError,
    },
    /// A `formatVersion` newer than this build reads (JOB-041).
    NewerVersion {
        /// The version the file names.
        found: u64,
    },
}

impl FileError {
    /// The error shown: `typed_json.too_large`, `typed_json.too_deep`, `typed_json.not_json`
    /// and `typed_json.repeated_name` (`InvalidInput`, with `line` and `column` where there is a
    /// place); `typed_json.invalid`, or `typed_json.too_deep` for a value deeper than
    /// [`MAX_VALUE_DEPTH`](crate::firestore::MAX_VALUE_DEPTH) (`InvalidInput`, with `rule`,
    /// `depth` and `line`); and
    /// `typed_json.version_newer` (`Unsupported`, with `found` and `supported`), whose message
    /// says that a newer FireCraft wrote the file.
    #[must_use]
    pub fn to_error(&self) -> Error {
        let at = |error: Error, place: Location| {
            error
                .with_fact(crate::text!("line"), place.line)
                .with_fact(crate::text!("column"), place.column)
        };
        match self {
            Self::Read(ReadError::TooLarge) => Error::new(
                Category::InvalidInput,
                crate::error_code!("typed_json.too_large"),
            ),
            Self::Read(ReadError::TooDeep(place)) => at(
                Error::new(
                    Category::InvalidInput,
                    crate::error_code!("typed_json.too_deep"),
                ),
                *place,
            ),
            Self::Read(ReadError::NotJson(place)) => at(
                Error::new(
                    Category::InvalidInput,
                    crate::error_code!("typed_json.not_json"),
                ),
                *place,
            ),
            Self::Read(ReadError::RepeatedName(place)) => at(
                Error::new(
                    Category::InvalidInput,
                    crate::error_code!("typed_json.repeated_name"),
                ),
                *place,
            ),
            Self::Decode { line, error } => error.to_error().with_fact(crate::text!("line"), *line),
            Self::NewerVersion { found } => Error::new(
                Category::Unsupported,
                crate::error_code!("typed_json.version_newer"),
            )
            .with_fact(crate::text!("found"), *found)
            .with_fact(crate::text!("supported"), FORMAT_VERSION),
        }
    }
}

fn decoded<T>(result: Result<T, DecodeError>) -> Result<T, FileError> {
    result.map_err(|error| FileError::Decode { line: 1, error })
}

fn text(value: &str) -> json::Value {
    json::Value::String(value.to_owned())
}

fn header_members(header: &Header) -> Vec<(String, json::Value)> {
    let mut members = vec![
        (String::from("firecraft"), text("export")),
        (
            String::from("formatVersion"),
            json::Value::Number(Number::from_u64(header.format_version)),
        ),
        (String::from("service"), text("firestore")),
    ];
    if let Some(time) = header.exported_at {
        members.push((String::from("exportedAt"), text(&time.format_rfc3339())));
    }
    if let Some(time) = header.read_time {
        members.push((String::from("readTime"), text(&time.format_rfc3339())));
    }
    if let Some(scope) = &header.scope {
        members.push((
            String::from("scope"),
            json::Value::Object(vec![
                (
                    String::from("collections"),
                    json::Value::Array(scope.collections.iter().map(|path| text(path)).collect()),
                ),
                (
                    String::from("subcollections"),
                    json::Value::Bool(scope.subcollections),
                ),
            ]),
        ));
    }
    members
}

fn invalid_member(name: &str, rule: DecodeRule) -> FileError {
    FileError::Decode {
        line: 1,
        error: DecodeError::new(rule).within(Step::Member(name.to_owned())),
    }
}

fn scope(value: &json::Value) -> Option<Scope> {
    let collections = value
        .get("collections")?
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect::<Option<Vec<String>>>()?;
    let subcollections = value.get("subcollections")?.as_bool()?;
    let known = value
        .as_object()?
        .iter()
        .all(|(name, _)| name == "collections" || name == "subcollections");
    known.then_some(Scope {
        collections,
        subcollections,
    })
}

/// Reads the header from the members of `value`. Members it does not know, `documents`
/// among them, are left to the caller and otherwise ignored.
fn read_header(value: &json::Value) -> Result<Header, FileError> {
    if !value.is_object() {
        return Err(FileError::Decode {
            line: 1,
            error: DecodeError::new(DecodeRule::HeaderInvalid),
        });
    }
    if value.get("firecraft").and_then(json::Value::as_str) != Some("export") {
        return Err(invalid_member("firecraft", DecodeRule::NotExport));
    }
    let version = value
        .get("formatVersion")
        .and_then(json::Value::as_u64)
        .filter(|version| *version >= 1)
        .ok_or_else(|| invalid_member("formatVersion", DecodeRule::VersionInvalid))?;
    if version > FORMAT_VERSION {
        return Err(FileError::NewerVersion { found: version });
    }
    if value.get("service").and_then(json::Value::as_str) != Some("firestore") {
        return Err(invalid_member("service", DecodeRule::ServiceUnknown));
    }
    let time = |name: &str| {
        value
            .get(name)
            .map(|time| decoded(header_time(time, name)))
            .transpose()
    };
    let scope = value
        .get("scope")
        .map(|value| scope(value).ok_or_else(|| invalid_member("scope", DecodeRule::HeaderInvalid)))
        .transpose()?;
    Ok(Header {
        format_version: version,
        exported_at: time("exportedAt")?,
        read_time: time("readTime")?,
        scope,
    })
}

/// Reads a Typed JSON file from `input` within `limits` (its depth never above
/// [`MAX_JSON_DEPTH`]), references without a database being in `this` one. One byte-order mark
/// at the start is skipped. A file of a newer `formatVersion` is refused before its documents
/// are read.
///
/// # Errors
///
/// [`FileError`].
pub fn read_file(
    input: &[u8],
    limits: Limits,
    this: &DatabaseName,
) -> Result<TypedJsonFile, FileError> {
    if input.len() > limits.max_bytes {
        return Err(FileError::Read(ReadError::TooLarge));
    }
    let value = json::read(without_mark(input), bounded(limits)).map_err(FileError::Read)?;
    let header = read_header(&value)?;
    let items = value
        .get("documents")
        .and_then(json::Value::as_array)
        .ok_or_else(|| invalid_member("documents", DecodeRule::DocumentsInvalid))?;
    let documents = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            decoded(decode_document(item, this).map_err(|error| {
                error
                    .within(Step::Index(index))
                    .within(Step::Member(String::from("documents")))
            }))
        })
        .collect::<Result<Vec<Document>, FileError>>()?;
    Ok(TypedJsonFile { header, documents })
}

/// Writes a Typed JSON file: the header's members, then `documents`.
#[must_use]
pub fn write_file(file: &TypedJsonFile, this: &DatabaseName, style: Style) -> String {
    let mut members = header_members(&file.header);
    members.push((
        String::from("documents"),
        json::Value::Array(
            file.documents
                .iter()
                .map(|document| encode_document(document, this))
                .collect(),
        ),
    ));
    json::write(&json::Value::Object(members), style)
}

/// Writes Typed JSON Lines: the header on the first line, then one envelope per line, each line
/// compact and ended by a line feed.
#[must_use]
pub fn write_lines(header: &Header, documents: &[Document], this: &DatabaseName) -> String {
    let mut out = json::write(&json::Value::Object(header_members(header)), Style::Compact);
    out.push('\n');
    for document in documents {
        json::write_into(&encode_document(document, this), Style::Compact, &mut out);
        out.push('\n');
    }
    out
}

/// Reads Typed JSON Lines from one buffer: the header line, then one envelope per line. The
/// whole buffer is held to `limits.max_bytes` and each line to `limits.max_depth` (never above
/// [`MAX_JSON_DEPTH`]). One byte-order mark at the start is skipped. A line may end in CR LF;
/// an empty line anywhere after the header is skipped, and its number still counts. Reading a
/// large file as a stream is JOB-046 (M3).
///
/// # Errors
///
/// [`FileError`], whose location or line is that of the file.
pub fn read_lines(
    input: &[u8],
    limits: Limits,
    this: &DatabaseName,
) -> Result<(Header, Vec<Document>), FileError> {
    if input.len() > limits.max_bytes {
        return Err(FileError::Read(ReadError::TooLarge));
    }
    let limits = bounded(limits);
    let mut header = None;
    let mut documents = Vec::new();
    for (index, line) in without_mark(input).split(|byte| *byte == b'\n').enumerate() {
        let number = u64::try_from(index).unwrap_or(u64::MAX).saturating_add(1);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() && header.is_some() {
            continue;
        }
        let moved = |place: Location| Location {
            line: number,
            column: place.column,
        };
        let value = json::read(line, limits).map_err(|error| {
            FileError::Read(match error {
                ReadError::TooLarge => ReadError::TooLarge,
                ReadError::TooDeep(place) => ReadError::TooDeep(moved(place)),
                ReadError::NotJson(place) => ReadError::NotJson(moved(place)),
                ReadError::RepeatedName(place) => ReadError::RepeatedName(moved(place)),
            })
        })?;
        if header.is_none() {
            header = Some(read_header(&value)?);
        } else {
            documents.push(
                decode_document(&value, this).map_err(|error| FileError::Decode {
                    line: number,
                    error,
                })?,
            );
        }
    }
    let header = header.ok_or(FileError::Read(ReadError::NotJson(Location {
        line: 1,
        column: 1,
    })))?;
    Ok((header, documents))
}

/// One value as Typed JSON text, without a header (the copy of FS-092, a map or array as text
/// for FS-085).
#[must_use]
pub fn write_value(value: &Value, this: &DatabaseName, style: Style) -> String {
    json::write(&encode(value, this), style)
}

/// Reads one value from Typed JSON text without a header, as the current version (JOB-041),
/// within `limits` (its depth never above [`MAX_JSON_DEPTH`]). The text is read strictly: a
/// byte-order mark is not JSON.
///
/// # Errors
///
/// [`FileError::Read`] or [`FileError::Decode`].
pub fn read_value(input: &[u8], limits: Limits, this: &DatabaseName) -> Result<Value, FileError> {
    let value = json::read(input, bounded(limits)).map_err(FileError::Read)?;
    decoded(decode(&value, this))
}

/// One document's envelope as Typed JSON text, without a header.
#[must_use]
pub fn write_document(document: &Document, this: &DatabaseName, style: Style) -> String {
    json::write(&encode_document(document, this), style)
}

/// Reads one document's envelope from Typed JSON text without a header, as the current version
/// (JOB-041), within `limits` (its depth never above [`MAX_JSON_DEPTH`]). The text is read
/// strictly: a byte-order mark is not JSON.
///
/// # Errors
///
/// [`FileError::Read`] or [`FileError::Decode`].
pub fn read_document(
    input: &[u8],
    limits: Limits,
    this: &DatabaseName,
) -> Result<Document, FileError> {
    let value = json::read(input, bounded(limits)).map_err(FileError::Read)?;
    decoded(decode_document(&value, this))
}
