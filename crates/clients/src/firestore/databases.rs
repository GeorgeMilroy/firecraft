//! The databases of a project (KC-011, FS-001): `GET /v1/projects/{p}/databases`, sent to a real
//! project only. An emulator does not serve this listing (KC-526), so the request is not built
//! for one (FS-173, CON-040).
//!
//! Each database is read with the attributes FS-001 shows (KC-040): its edition, its mode, whether
//! Firestore data access is enabled, its location and point-in-time recovery. An attribute that is
//! absent, holds its `…_UNSPECIFIED` value or a value this build does not know is kept as such
//! ([`Attribute`]), never an error: FS-003 decides what each is read as.

use firecraft_model::firestore::{DatabaseName, Edition};
use firecraft_model::json;
use firecraft_model::{Category, Error, ErrorCode, error_code, text};
use firecraft_ports::{HttpRequest, Method};

use super::address::{Target, address};
use super::{
    Counts, Destination, FirestoreError, LISTING_ANSWER_LIMIT, PlaceStep, read_object, unreadable,
};
use crate::received::ReceivedText;
use crate::request::{ProjectId, Request};
use crate::retry::Retrier;

/// The database listing was asked of an emulator, which does not serve it (KC-526, FS-173):
/// `Unsupported`.
pub const DATABASE_LIST_UNSUPPORTED: ErrorCode = error_code!("firestore.database_list_unsupported");

/// An attribute of a listed database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Attribute<T> {
    /// A value FireCraft knows.
    Known(T),
    /// The answer did not hold it.
    Absent,
    /// The answer held its `…_UNSPECIFIED` value.
    Unspecified,
    /// The answer held a value this build does not know, kept as received: "not known".
    NotKnown(ReceivedText),
}

impl<T> Attribute<T> {
    /// The value, when it is known.
    #[must_use]
    pub const fn known(&self) -> Option<&T> {
        match self {
            Self::Known(value) => Some(value),
            Self::Absent | Self::Unspecified | Self::NotKnown(_) => None,
        }
    }
}

/// A database's `type` (KC-040, KC-471).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DatabaseMode {
    /// `FIRESTORE_NATIVE`.
    FirestoreNative,
    /// `DATASTORE_MODE`: listed, never opened (FS-003).
    DatastoreMode,
}

/// A database's `firestoreDataAccessMode` (KC-040).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DataAccess {
    /// `DATA_ACCESS_MODE_ENABLED`.
    Enabled,
    /// `DATA_ACCESS_MODE_DISABLED`.
    Disabled,
}

/// A database's `pointInTimeRecoveryEnablement` (KC-040).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PointInTimeRecovery {
    /// `POINT_IN_TIME_RECOVERY_ENABLED`.
    Enabled,
    /// `POINT_IN_TIME_RECOVERY_DISABLED`.
    Disabled,
}

/// One database of the listing, with the attributes of FS-001.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListedDatabase {
    /// Its name; the ID is [`DatabaseName::database`].
    pub name: DatabaseName,
    /// `databaseEdition`.
    pub edition: Attribute<Edition>,
    /// `type`.
    pub mode: Attribute<DatabaseMode>,
    /// `firestoreDataAccessMode`.
    pub firestore_access: Attribute<DataAccess>,
    /// `locationId`, as received.
    pub location: Option<ReceivedText>,
    /// `pointInTimeRecoveryEnablement`.
    pub point_in_time_recovery: Attribute<PointInTimeRecovery>,
}

/// The listing: every database of the project, in the answer's order. It reads no document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatabaseListing {
    /// The databases.
    pub databases: Vec<ListedDatabase>,
    /// Nothing to count: the listing reads no document.
    pub counts: Counts,
}

/// The request of the listing of `project`'s databases.
///
/// # Errors
///
/// [`DATABASE_LIST_UNSUPPORTED`] for an emulator destination: nothing is built.
pub fn list_databases_request(
    project: &ProjectId,
    destination: &Destination,
) -> Result<HttpRequest, Error> {
    if destination.is_emulator() {
        return Err(Error::new(Category::Unsupported, DATABASE_LIST_UNSUPPORTED));
    }
    address(Method::Get, Target::Databases(project), &[])
}

/// Lists the databases of `project` (FS-001).
///
/// # Errors
///
/// [`FirestoreError`]; [`DATABASE_LIST_UNSUPPORTED`] for an emulator, before anything is sent.
pub async fn list_databases(
    runner: &Retrier<'_>,
    project: &ProjectId,
    destination: &Destination,
) -> Result<DatabaseListing, FirestoreError> {
    let request = Request::FirestoreDatabases;
    let built = list_databases_request(project, destination).map_err(FirestoreError::NotSent)?;
    let answered = runner
        .read(request, built, LISTING_ANSWER_LIMIT)
        .await
        .map_err(FirestoreError::Failed)?;
    let answer = read_object(request, &answered.body, LISTING_ANSWER_LIMIT)?;
    read_listing(&answer)
}

/// The listing in `answer`.
pub(crate) fn read_listing(answer: &json::Value) -> Result<DatabaseListing, FirestoreError> {
    let request = Request::FirestoreDatabases;
    let items = match answer.get("databases") {
        None => &[][..],
        Some(json::Value::Array(items)) => items.as_slice(),
        Some(_) => return Err(unreadable(request, text!("databases_invalid"), Vec::new())),
    };
    let mut databases = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let name = item
            .get("name")
            .and_then(json::Value::as_str)
            .and_then(DatabaseName::parse)
            .ok_or_else(|| {
                unreadable(
                    request,
                    text!("database_name_invalid"),
                    vec![PlaceStep::Entry(index)],
                )
            })?;
        databases.push(ListedDatabase {
            name,
            edition: attribute(item, "databaseEdition", |text| match text {
                "STANDARD" => Some(Edition::Standard),
                "ENTERPRISE" => Some(Edition::Enterprise),
                _ => None,
            }),
            mode: attribute(item, "type", |text| match text {
                "FIRESTORE_NATIVE" => Some(DatabaseMode::FirestoreNative),
                "DATASTORE_MODE" => Some(DatabaseMode::DatastoreMode),
                _ => None,
            }),
            firestore_access: attribute(item, "firestoreDataAccessMode", |text| match text {
                "DATA_ACCESS_MODE_ENABLED" => Some(DataAccess::Enabled),
                "DATA_ACCESS_MODE_DISABLED" => Some(DataAccess::Disabled),
                _ => None,
            }),
            location: item
                .get("locationId")
                .and_then(json::Value::as_str)
                .filter(|text| !text.is_empty())
                .map(|text| ReceivedText::new(text.to_owned())),
            point_in_time_recovery: attribute(item, "pointInTimeRecoveryEnablement", |text| {
                match text {
                    "POINT_IN_TIME_RECOVERY_ENABLED" => Some(PointInTimeRecovery::Enabled),
                    "POINT_IN_TIME_RECOVERY_DISABLED" => Some(PointInTimeRecovery::Disabled),
                    _ => None,
                }
            }),
        });
    }
    Ok(DatabaseListing {
        databases,
        counts: Counts::default(),
    })
}

/// The enum member `name` of `item`, read by `known`.
fn attribute<T>(item: &json::Value, name: &str, known: impl Fn(&str) -> Option<T>) -> Attribute<T> {
    match item.get(name) {
        None | Some(json::Value::Null) => Attribute::Absent,
        Some(json::Value::String(text)) if text.ends_with("_UNSPECIFIED") => Attribute::Unspecified,
        Some(json::Value::String(text)) => known(text).map_or_else(
            || Attribute::NotKnown(ReceivedText::new(text.clone())),
            Attribute::Known,
        ),
        // Not a string at all: kept as not known, with nothing of it.
        Some(_) => Attribute::NotKnown(ReceivedText::new(String::new())),
    }
}
