//! The pure parts of the typed editors (UX-113, FS-081 to FS-085, FS-029, FS-093, FS-094): a
//! value being edited ([`Draft`]), what it reads back as, what may be added where, the changes
//! of a field's type, and the size of the document against its limit.
//!
//! A draft holds what its editor shows: for each type, the text `typed_json::text` writes, and
//! reads back with the same module, so that what an editor shows for a value is that value
//! again; a boolean as a choice; an array and a map as their entries. No editor parses or
//! formats a value any other way. A value FireCraft does not edit (FS-094) is carried whole and
//! shown read-only.
//!
//! A draft is never turned into a request here: [`Edited`] is what a save hands back, the edited
//! fields with their difference from the document as read and the field paths of FS-087's mask.

use firecraft_i18n::tr;
use firecraft_model::firestore::{
    Conversion, DatabaseName, Edition, FieldPath, GeoPoint, Kind, MAX_NESTING, Map, RangeRule,
    Reference, Value, check_field_name, check_geopoint, convert,
};
use firecraft_model::typed_json::text::{self as editor, TextError};

use super::diff::{DiffPath, RecordDiff, Step, diff_fields, update_mask};
use super::json::range_text;
use super::list::touch;
use crate::tokens::data::{PERCENT, SIZE_WARNING_SHARE};

/// How a bytes value is typed (FS-081).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BytesForm {
    /// Standard base64 with padding.
    #[default]
    Base64,
    /// Hexadecimal, two digits a byte.
    Hex,
}

/// One named entry of a map being edited.
#[derive(Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub draft: Draft,
}

/// A value as its editor holds it.
#[derive(Clone, PartialEq)]
pub enum Draft {
    Null,
    Boolean(bool),
    /// The decimal text.
    Integer(String),
    /// The shortest text that reads back, or `NaN`, `Infinity`, `-Infinity`.
    Double(String),
    /// RFC 3339 text, in any time zone; written in UTC with six fraction digits.
    Timestamp(String),
    String(String),
    Bytes {
        text: String,
        form: BytesForm,
    },
    /// A path in this database, or with `other_database` a path in `database`, another
    /// database of this project, chosen explicitly (FS-081, FS-007). A reference read from the
    /// server into another project keeps that project, shown and not edited.
    Reference {
        path: String,
        other_database: bool,
        database: String,
        project: Option<String>,
    },
    GeoPoint {
        latitude: String,
        longitude: String,
    },
    Array(Vec<Draft>),
    Map(Vec<Entry>),
    /// A value FireCraft does not edit (FS-094), carried as it was.
    ReadOnly(Value),
}

/// Why a draft does not read back as a value: where, and in words.
#[derive(Clone, PartialEq, Eq)]
pub struct DraftError {
    pub path: DiffPath,
    pub message: String,
}

impl Draft {
    /// The draft of `value`: what its editor shows for it.
    #[must_use]
    pub fn of(value: &Value, this: &DatabaseName) -> Self {
        if value.is_read_only() {
            return Self::ReadOnly(value.clone());
        }
        match value {
            Value::Null => Self::Null,
            Value::Boolean(flag) => Self::Boolean(*flag),
            Value::Integer(number) => Self::Integer(editor::format_integer(*number)),
            Value::Double(number) => Self::Double(editor::format_double(*number)),
            Value::Timestamp(time) => Self::Timestamp(editor::format_timestamp(*time)),
            Value::String(text) => Self::String(text.clone()),
            Value::Bytes(bytes) => Self::Bytes {
                text: editor::format_bytes(bytes),
                form: BytesForm::Base64,
            },
            Value::Reference(reference) => {
                let other_database = &reference.database != this;
                Self::Reference {
                    path: reference.path.format(),
                    other_database,
                    database: if other_database {
                        reference.database.database().to_owned()
                    } else {
                        String::new()
                    },
                    project: (reference.database.project() != this.project())
                        .then(|| reference.database.project().to_owned()),
                }
            }
            Value::GeoPoint(point) => Self::GeoPoint {
                latitude: editor::format_double(point.latitude),
                longitude: editor::format_double(point.longitude),
            },
            Value::Array(items) => {
                Self::Array(items.iter().map(|item| Self::of(item, this)).collect())
            }
            Value::Map(map) => Self::Map(entries(map, this)),
            Value::Vector(_) => Self::ReadOnly(value.clone()),
        }
    }

    /// A new, empty value of `kind`, as an editor starts one: null, false, 0, 0.0, the Unix
    /// epoch, the empty string, no bytes, an empty path, latitude and longitude 0, an empty
    /// array or map. A vector is not offered (FS-094, FS-196).
    #[must_use]
    pub fn new(kind: Kind, this: &DatabaseName) -> Option<Self> {
        let value = match kind {
            Kind::Null => Value::Null,
            Kind::Boolean => Value::Boolean(false),
            Kind::Integer => Value::Integer(0),
            Kind::Double => Value::Double(0.0),
            Kind::Timestamp => Value::Timestamp(firecraft_model::firestore::Timestamp::EPOCH),
            Kind::String => Value::String(String::new()),
            Kind::Bytes => Value::Bytes(Vec::new()),
            Kind::Reference => {
                return Some(Self::Reference {
                    path: String::new(),
                    other_database: false,
                    database: String::new(),
                    project: None,
                });
            }
            Kind::GeoPoint => Value::GeoPoint(GeoPoint {
                latitude: 0.0,
                longitude: 0.0,
            }),
            Kind::Array => Value::Array(Vec::new()),
            Kind::Map => Value::Map(Map::new()),
            Kind::Vector => return None,
        };
        Some(Self::of(&value, this))
    }

    /// The type the draft is of.
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::Null => Kind::Null,
            Self::Boolean(_) => Kind::Boolean,
            Self::Integer(_) => Kind::Integer,
            Self::Double(_) => Kind::Double,
            Self::Timestamp(_) => Kind::Timestamp,
            Self::String(_) => Kind::String,
            Self::Bytes { .. } => Kind::Bytes,
            Self::Reference { .. } => Kind::Reference,
            Self::GeoPoint { .. } => Kind::GeoPoint,
            Self::Array(_) => Kind::Array,
            Self::Map(_) => Kind::Map,
            Self::ReadOnly(value) => value.kind(),
        }
    }

    /// The value the draft reads back as, with the edition's limit on strings and bytes.
    ///
    /// # Errors
    ///
    /// The first place that does not read back, and why.
    pub fn value(&self, this: &DatabaseName, edition: Edition) -> Result<Value, DraftError> {
        self.value_at(this, edition, &DiffPath::default())
    }

    fn value_at(
        &self,
        this: &DatabaseName,
        edition: Edition,
        at: &DiffPath,
    ) -> Result<Value, DraftError> {
        touch(1);
        let fail = |message: String| DraftError {
            path: at.clone(),
            message,
        };
        let text = |error: TextError| fail(text_error(error));
        let value = match self {
            Self::Null => Value::Null,
            Self::Boolean(flag) => Value::Boolean(*flag),
            Self::Integer(text_value) => {
                Value::Integer(editor::parse_integer(text_value).map_err(text)?)
            }
            Self::Double(text_value) => {
                Value::Double(editor::parse_double(text_value).map_err(text)?)
            }
            Self::Timestamp(text_value) => {
                Value::Timestamp(editor::parse_timestamp(text_value).map_err(text)?)
            }
            Self::String(text_value) => Value::String(text_value.clone()),
            Self::Bytes {
                text: text_value,
                form,
            } => Value::Bytes(
                match form {
                    BytesForm::Base64 => editor::parse_bytes(text_value),
                    BytesForm::Hex => editor::parse_bytes_hex(text_value),
                }
                .map_err(text)?,
            ),
            Self::Reference {
                path,
                other_database,
                database,
                project,
            } => Value::Reference(match project {
                Some(project) => foreign_reference(project, database, path).map_err(fail)?,
                None => reference(path, *other_database, database, this).map_err(fail)?,
            }),
            Self::GeoPoint {
                latitude,
                longitude,
            } => {
                let point = GeoPoint {
                    latitude: editor::parse_double(latitude).map_err(text)?,
                    longitude: editor::parse_double(longitude).map_err(text)?,
                };
                check_geopoint(point).map_err(|rule| fail(range_text(rule)))?;
                Value::GeoPoint(point)
            }
            Self::Array(items) => Value::Array(
                items
                    .iter()
                    .enumerate()
                    .map(|(index, item)| item.value_at(this, edition, &at.with(Step::Index(index))))
                    .collect::<Result<_, _>>()?,
            ),
            Self::Map(map) => Value::Map(map_value(map, this, edition, at)?),
            Self::ReadOnly(value) => value.clone(),
        };
        check_size(&value, edition).map_err(fail)?;
        Ok(value)
    }
}

/// A map's entries, in the map's order.
#[must_use]
pub fn entries(map: &Map, this: &DatabaseName) -> Vec<Entry> {
    map.iter()
        .map(|(name, value)| Entry {
            name: name.clone(),
            draft: Draft::of(value, this),
        })
        .collect()
}

/// The map `entries` read back as: every name allowed by KC-482 and used once.
///
/// # Errors
///
/// The first entry that does not read back, a name that breaks a rule, or a name used twice.
pub fn map_value(
    entries: &[Entry],
    this: &DatabaseName,
    edition: Edition,
    at: &DiffPath,
) -> Result<Map, DraftError> {
    let mut map = Map::new();
    for entry in entries {
        let here = at.with(Step::Field(entry.name.clone()));
        if let Err(rule) = check_field_name(&entry.name) {
            return Err(DraftError {
                path: here,
                message: super::json::rule_text(firecraft_model::firestore::WriteRule::FieldName(
                    rule,
                )),
            });
        }
        if map.get(&entry.name).is_some() {
            return Err(DraftError {
                path: here,
                message: tr!("Another field of this map has the same name."),
            });
        }
        let value = entry.draft.value_at(this, edition, &here)?;
        map.insert(entry.name.clone(), value);
    }
    Ok(map)
}

/// A string or bytes value within its edition's limit (FS-081, KC-518).
fn check_size(value: &Value, edition: Edition) -> Result<(), String> {
    let limit = edition.max_value_bytes();
    let rule = match value {
        Value::String(_) => RangeRule::StringSize { limit },
        Value::Bytes(_) => RangeRule::BytesSize { limit },
        _ => return Ok(()),
    };
    if raw_len(value) > limit {
        Err(range_text(rule))
    } else {
        Ok(())
    }
}

/// The bytes of a string's UTF-8 or of a bytes value, which its edition's limit is held to.
fn raw_len(value: &Value) -> u64 {
    let length = match value {
        Value::String(text) => text.len(),
        Value::Bytes(bytes) => bytes.len(),
        _ => 0,
    };
    u64::try_from(length).unwrap_or(u64::MAX)
}

/// The bytes of a string or bytes value against its edition's limit: `(size, limit)`
/// (FS-081, KC-518).
#[must_use]
pub fn value_bytes(value: &Value, edition: Edition) -> (u64, u64) {
    (raw_len(value), edition.max_value_bytes())
}

/// What a text editor's refusal says, naming the range where the text parses but is outside
/// it (FS-081).
#[must_use]
pub fn text_error(error: TextError) -> String {
    match error {
        TextError::OutOfRange(rule) => range_text(rule),
        TextError::Malformed(kind) => match kind {
            Kind::Boolean => tr!("Enter true or false."),
            Kind::Integer => tr!("Enter a whole number in decimal, such as -42."),
            Kind::Double => {
                tr!("Enter a number, such as 42 or 0.5, or NaN, Infinity or -Infinity.")
            }
            Kind::Timestamp => tr!(
                "Enter an RFC 3339 time with its zone, such as 2026-12-19T10:15:30.123456Z or 2026-12-19T11:15:30+01:00."
            ),
            Kind::Reference => tr!("Enter a document path, such as users/ada."),
            Kind::GeoPoint => tr!("Enter a latitude and a longitude."),
            Kind::Bytes => tr!("Enter standard base64 with padding, or hexadecimal."),
            _ => tr!("This is not a value of this type."),
        },
    }
}

/// The reference a reference editor's fields name: a path in this database, or in another
/// database of the same project when that is chosen (FS-081, FS-007).
fn reference(
    path: &str,
    other_database: bool,
    database: &str,
    this: &DatabaseName,
) -> Result<Reference, String> {
    let text = if other_database {
        format!("{database}/{path}")
    } else {
        path.to_owned()
    };
    let read = editor::parse_reference(&text, this).map_err(text_error)?;
    let same = &read.database == this;
    if other_database && (same || read.database.project() != this.project()) {
        return Err(tr!("Enter the ID of another database of this project."));
    }
    if !other_database && !same {
        return Err(tr!(
            "A path in this database has an even number of segments; to refer to another database, choose it explicitly."
        ));
    }
    Ok(read)
}

/// A reference into another project, as it was read: its project and database are kept, and its
/// path must still pass FS-080's rules.
fn foreign_reference(project: &str, database: &str, path: &str) -> Result<Reference, String> {
    let database = DatabaseName::new(project, database)
        .ok_or_else(|| tr!("Enter the ID of another database of this project."))?;
    let path = firecraft_model::firestore::DocumentPath::parse(path)
        .map_err(|_| text_error(TextError::Malformed(Kind::Reference)))?;
    Ok(Reference { database, path })
}

/// Whether a container at `level` (a top-level field's map or array is level 1) may take a
/// child of `kind`, and why not (FS-083, UX-083): a map or array may not go deeper than 20
/// levels, and on Standard an array may not stand directly inside an array.
pub fn may_add(parent: Kind, level: usize, kind: Kind, edition: Edition) -> Result<(), String> {
    let container = matches!(kind, Kind::Map | Kind::Array);
    if container && level.saturating_add(1) > MAX_NESTING {
        return Err(tr!(
            "A map or array here would be nested deeper than the 20 levels Firestore allows."
        ));
    }
    if parent == Kind::Array && kind == Kind::Array && !edition.allows_array_in_array() {
        return Err(tr!(
            "An array directly inside an array is not allowed on a Standard database."
        ));
    }
    if kind == Kind::Vector {
        return Err(tr!("FireCraft does not edit vectors yet."));
    }
    Ok(())
}

/// One change of type a value may make (FS-085), as the menu lists it: the type, and what the
/// value becomes there.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeChange {
    pub kind: Kind,
    pub outcome: Outcome,
}

/// What a value becomes in another type.
#[derive(Clone, PartialEq)]
pub enum Outcome {
    /// Exactly this value, applied at once.
    Exact(Value),
    /// This value, which loses something: applied only once the loss is confirmed.
    Lossy(Value),
    /// Refused, for this reason.
    Refused(String),
}

/// A value and the reason it is refused may hold remote data (SEC-091).
impl std::fmt::Debug for Outcome {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Exact(value) => formatter
                .debug_tuple(crate::wire!("exact"))
                .field(value)
                .finish(),
            Self::Lossy(value) => formatter
                .debug_tuple(crate::wire!("lossy"))
                .field(value)
                .finish(),
            Self::Refused(reason) => formatter
                .debug_tuple(crate::wire!("refused"))
                .field(&reason.len())
                .finish(),
        }
    }
}

/// Every change of type `value` may make, in the order of `kinds`: those FS-085 offers, exact,
/// lossy or refused with the reason; the pairs it does not offer are not listed.
#[must_use]
pub fn type_changes(value: &Value, kinds: &[Kind], this: &DatabaseName) -> Vec<TypeChange> {
    kinds
        .iter()
        .filter_map(|kind| {
            let outcome = match convert(value, *kind, this) {
                Ok(Conversion::Exact(value)) => Outcome::Exact(value),
                Ok(Conversion::Lossy(value)) => Outcome::Lossy(value),
                Ok(Conversion::NotOffered) => return None,
                Err(error) => Outcome::Refused(conversion_refusal(&error, *kind)),
            };
            Some(TypeChange {
                kind: *kind,
                outcome,
            })
        })
        .collect()
}

/// An empty editor for a new value of `kind`: as [`Draft::new`], but without a number or a time
/// that nobody typed.
#[must_use]
pub fn blank(kind: Kind, this: &DatabaseName) -> Option<Draft> {
    Some(match kind {
        Kind::Integer => Draft::Integer(String::new()),
        Kind::Double => Draft::Double(String::new()),
        Kind::Timestamp => Draft::Timestamp(String::new()),
        Kind::GeoPoint => Draft::GeoPoint {
            latitude: String::new(),
            longitude: String::new(),
        },
        other => return Draft::new(other, this),
    })
}

/// `draft` as a value of `kind`, for a value that is being written: the same value when it has
/// one of that type, else the text that was typed, which is then what is to be mended, else an
/// empty editor.
#[must_use]
pub fn retyped(draft: &Draft, kind: Kind, this: &DatabaseName, edition: Edition) -> Option<Draft> {
    let typed = match draft {
        Draft::Integer(text)
        | Draft::Double(text)
        | Draft::Timestamp(text)
        | Draft::String(text)
        | Draft::Bytes { text, .. }
        | Draft::Reference { path: text, .. } => text.as_str(),
        _ => "",
    };
    if !typed.is_empty()
        && let Ok(value) = draft.value(this, edition)
        && let Some(change) = type_changes(&value, &[kind], this).into_iter().next()
        && let Outcome::Exact(value) = change.outcome
    {
        return Some(Draft::of(&value, this));
    }
    let mut empty = blank(kind, this)?;
    if let Draft::Integer(text)
    | Draft::Double(text)
    | Draft::Timestamp(text)
    | Draft::String(text)
    | Draft::Bytes { text, .. }
    | Draft::Reference { path: text, .. } = &mut empty
    {
        typed.clone_into(text);
    }
    Some(empty)
}

/// Why a conversion is refused, in words (FS-085).
fn conversion_refusal(error: &firecraft_model::Error, kind: Kind) -> String {
    let code = error.code().as_str();
    if code == crate::wire!("firestore.value_text_invalid") {
        tr!("The text is not a value of the new type.")
    } else if code == crate::wire!("firestore.value_out_of_range") {
        tr!("The text names a value outside the new type's range.")
    } else if kind == Kind::Integer {
        tr!("NaN, an infinity or a double beyond the 64-bit range has no integer.")
    } else {
        tr!("These bytes are not UTF-8 text.")
    }
}

/// The size of a document against its edition's limit (FS-028, FS-029).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SizeReport {
    pub size: u64,
    pub limit: u64,
    /// At 90% of the limit or more: warned of.
    pub warn: bool,
    /// Above the limit: the editor refuses to save (FS-093).
    pub over: bool,
}

impl SizeReport {
    /// The share of the limit, in whole percent.
    #[must_use]
    pub fn percent(&self) -> u64 {
        if self.limit == 0 {
            return 0;
        }
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a share shown in whole percent"
        )]
        let percent = ((self.size as f64 / self.limit as f64) * PERCENT).floor() as u64;
        percent
    }
}

/// `size` against `edition`'s limit.
#[must_use]
pub fn size_report(size: u64, edition: Edition) -> SizeReport {
    let limit = edition.max_document_bytes();
    #[allow(clippy::cast_precision_loss, reason = "a share of a limit")]
    let warn = size as f64 >= limit as f64 * SIZE_WARNING_SHARE;
    SizeReport {
        size,
        limit,
        warn,
        over: size > limit,
    }
}

/// What a save hands back: what the caller needs to show the difference (UX-114) and to build
/// the update of FS-087. It builds no request.
#[derive(Clone, Debug, PartialEq)]
pub struct Edited {
    /// The document's fields as edited.
    pub fields: Map,
    /// Their difference from the fields as read.
    pub diff: RecordDiff,
    /// The field paths the update's mask lists (FS-087).
    pub mask: Vec<FieldPath>,
}

impl Edited {
    /// The edit of `opened` into `fields`, or `None` when nothing changed.
    #[must_use]
    pub fn of(opened: &Map, fields: Map) -> Option<Self> {
        let diff = diff_fields(Some(opened), Some(&fields));
        if diff.changes.is_empty() {
            return None;
        }
        let mask = update_mask(&diff.changes);
        Some(Self { fields, diff, mask })
    }
}

// A draft's texts and an entry's name are the project's data (SEC-091): their `Debug` forms
// show the type and the sizes only.

impl std::fmt::Debug for Entry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.name.len())
            .field(&self.draft)
            .finish()
    }
}

impl std::fmt::Debug for Draft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut tuple = f.debug_tuple(std::any::type_name::<Self>());
        tuple.field(&self.kind());
        match self {
            Self::Array(items) => tuple.field(items),
            Self::Map(entries) => tuple.field(entries),
            Self::ReadOnly(value) => tuple.field(value),
            _ => &mut tuple,
        };
        tuple.finish()
    }
}

impl std::fmt::Debug for DraftError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.path)
            .field(&self.message.len())
            .finish()
    }
}
