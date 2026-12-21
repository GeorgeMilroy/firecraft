//! The rules of a project's databases that are the engine's, each a pure function: whether a
//! listed database opens (FS-003), how each attribute is shown (FS-001), and the console page
//! offered when a project has no database (CON-115).

use firecraft_clients::firestore::{
    Attribute, DataAccess, DatabaseMode, ListedDatabase, PointInTimeRecovery, encode_id,
};
use firecraft_model::firestore::Edition;
use firecraft_model::{Category, Error, ErrorCode, StaticText, error_code, text};
use schemars::JsonSchema;
use serde::Serialize;

use crate::connections::view::Shown;

#[cfg(test)]
mod tests;

/// A database that is listed but must not open (FS-003): `Unsupported`.
pub const DATABASE_UNSUPPORTED: ErrorCode = error_code!("firestore.database_unsupported");

/// A property of a listed database that FS-003 reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, JsonSchema)]
pub enum Property {
    /// `databaseEdition`.
    #[serde(rename = "databaseEdition")]
    Edition,
    /// `type`.
    #[serde(rename = "type")]
    Mode,
    /// `firestoreDataAccessMode`.
    #[serde(rename = "firestoreDataAccessMode")]
    FirestoreAccess,
}

impl Property {
    /// The property's name in the database resource (KC-040).
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::Edition => text!("databaseEdition"),
            Self::Mode => text!("type"),
            Self::FirestoreAccess => text!("firestoreDataAccessMode"),
        }
    }
}

/// How a property was received, when it was not a value FireCraft knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Received {
    /// A value FireCraft knows, named as the resource names it.
    Value(StaticText),
    /// The answer did not hold it.
    Absent,
    /// The answer held its `…_UNSPECIFIED` value.
    Unspecified,
    /// The answer held a value this build does not know.
    NotKnown,
}

impl Received {
    /// The name the refusal and the note give it.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::Value(value) => value,
            Self::Absent => text!("absent"),
            Self::Unspecified => text!("unspecified"),
            Self::NotKnown => text!("not_known"),
        }
    }
}

/// A property that was absent, unspecified or not known, and the value FS-003 reads it as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ReadAs {
    /// The property.
    pub property: Property,
    /// How it was received.
    pub received: Received,
    /// The value it is read as.
    pub read_as: StaticText,
}

/// Why a listed database must not open (FS-003).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported {
    /// The property that decides it.
    pub property: Property,
    /// Its value as received.
    pub received: Received,
    /// The value it was read as, when it was absent or unspecified.
    pub read_as: Option<StaticText>,
    /// The edition the database is read as: an Enterprise database's access mode can be changed
    /// after its creation (KC-470).
    pub edition: Edition,
}

impl Unsupported {
    /// The error shown when the database is selected (ARC-050): `Unsupported` with
    /// [`DATABASE_UNSUPPORTED`], naming the property, its value, the value it was read as and the
    /// edition.
    #[must_use]
    pub fn error(&self) -> Error {
        let mut error = Error::new(Category::Unsupported, DATABASE_UNSUPPORTED)
            .with_fact(text!("property"), self.property.name())
            .with_fact(text!("value"), self.received.name())
            .with_fact(text!("edition"), edition_name(self.edition));
        if let Some(read_as) = self.read_as {
            error = error.with_fact(text!("read_as"), read_as);
        }
        error
    }
}

/// What FS-003 makes of a listed database: whether it opens, the edition it is read as, and the
/// notes of the attributes read as another value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judgement {
    /// Why it must not open, when it must not.
    pub unsupported: Option<Unsupported>,
    /// The edition it is read as.
    pub edition: Edition,
    /// The attributes that were absent, unspecified or not known, each with what it was read as.
    pub read_as: Vec<ReadAs>,
}

const fn edition_name(edition: Edition) -> StaticText {
    match edition {
        Edition::Standard => text!("STANDARD"),
        Edition::Enterprise => text!("ENTERPRISE"),
    }
}

fn received<T>(attribute: &Attribute<T>, known: fn(&T) -> StaticText) -> Received {
    match attribute {
        Attribute::Known(value) => Received::Value(known(value)),
        Attribute::Absent => Received::Absent,
        Attribute::Unspecified => Received::Unspecified,
        Attribute::NotKnown(_) => Received::NotKnown,
    }
}

const fn mode_name(mode: &DatabaseMode) -> StaticText {
    match mode {
        DatabaseMode::FirestoreNative => text!("FIRESTORE_NATIVE"),
        DatabaseMode::DatastoreMode => text!("DATASTORE_MODE"),
    }
}

const fn access_name(access: &DataAccess) -> StaticText {
    match access {
        DataAccess::Enabled => text!("DATA_ACCESS_MODE_ENABLED"),
        DataAccess::Disabled => text!("DATA_ACCESS_MODE_DISABLED"),
    }
}

const fn recovery_name(recovery: &PointInTimeRecovery) -> StaticText {
    match recovery {
        PointInTimeRecovery::Enabled => text!("POINT_IN_TIME_RECOVERY_ENABLED"),
        PointInTimeRecovery::Disabled => text!("POINT_IN_TIME_RECOVERY_DISABLED"),
    }
}

const fn edition_of(edition: &Edition) -> StaticText {
    edition_name(*edition)
}

/// FS-003 over a listed database's edition, mode and Firestore data access, and nothing else:
///
/// - an edition absent, unspecified or not known is read as Standard;
/// - a mode absent or unspecified is read as `FIRESTORE_NATIVE`; `DATASTORE_MODE` does not open,
///   and neither does a mode this build does not know, which may be no Firestore at all;
/// - a data access absent or unspecified is read as the edition's default, enabled on Standard
///   and disabled on Enterprise (KC-470); `DATA_ACCESS_MODE_DISABLED` does not open, and neither
///   does a value this build does not know, which may not enable Firestore's.
///
/// The mode decides before the access.
#[must_use]
pub fn judge(
    edition: &Attribute<Edition>,
    mode: &Attribute<DatabaseMode>,
    access: &Attribute<DataAccess>,
) -> Judgement {
    let mut read_as = Vec::new();
    let read_edition = match edition {
        Attribute::Known(edition) => *edition,
        _ => {
            read_as.push(ReadAs {
                property: Property::Edition,
                received: received(edition, edition_of),
                read_as: edition_name(Edition::Standard),
            });
            Edition::Standard
        }
    };
    let refuse = |property, received, read_as| Unsupported {
        property,
        received,
        read_as,
        edition: read_edition,
    };
    let mut unsupported = match mode {
        Attribute::Known(DatabaseMode::FirestoreNative) => None,
        Attribute::Known(DatabaseMode::DatastoreMode) | Attribute::NotKnown(_) => {
            Some(refuse(Property::Mode, received(mode, mode_name), None))
        }
        Attribute::Absent | Attribute::Unspecified => {
            read_as.push(ReadAs {
                property: Property::Mode,
                received: received(mode, mode_name),
                read_as: text!("FIRESTORE_NATIVE"),
            });
            None
        }
    };
    let access_refusal = match access {
        Attribute::Known(DataAccess::Enabled) => None,
        Attribute::Known(DataAccess::Disabled) | Attribute::NotKnown(_) => Some(refuse(
            Property::FirestoreAccess,
            received(access, access_name),
            None,
        )),
        Attribute::Absent | Attribute::Unspecified => {
            let (default, opens) = match read_edition {
                Edition::Standard => (DataAccess::Enabled, true),
                Edition::Enterprise => (DataAccess::Disabled, false),
            };
            read_as.push(ReadAs {
                property: Property::FirestoreAccess,
                received: received(access, access_name),
                read_as: access_name(&default),
            });
            (!opens).then(|| {
                refuse(
                    Property::FirestoreAccess,
                    received(access, access_name),
                    Some(access_name(&default)),
                )
            })
        }
    };
    if unsupported.is_none() {
        unsupported = access_refusal;
    }
    Judgement {
        unsupported,
        edition: read_edition,
        read_as,
    }
}

/// The judgement of `database`.
#[must_use]
pub fn judge_listed(database: &ListedDatabase) -> Judgement {
    judge(
        &database.edition,
        &database.mode,
        &database.firestore_access,
    )
}

// ----- the console page of CON-115 -------------------------------------------------------------

/// The Firebase console's Firestore page of a project, before the project ID: KC-508 records the
/// pages under `https://console.firebase.google.com/project/{project}/firestore`.
const CONSOLE_PROJECT: &str = "https://console.firebase.google.com/project/";

/// What follows the project ID: the project's Firestore databases.
const CONSOLE_FIRESTORE: &str = "/firestore";

/// The longest project ID put into an address (SEC-011).
const MAX_PROJECT_ID_BYTES: usize = 128;

/// The console page of `project`'s Firestore databases (CON-115): a constant, the project ID
/// percent-encoded byte for byte but the ASCII letters, digits and `-._~`, and a constant. The
/// address is returned for the interface to show, or open through the confirmation of SEC-032;
/// it is never opened here. `None` for a project ID that SEC-011 refuses: empty, longer than 128
/// bytes, or holding anything but printable ASCII without a space.
#[must_use]
pub fn console_address(project: &str) -> Option<String> {
    let valid = !project.is_empty()
        && project.len() <= MAX_PROJECT_ID_BYTES
        && project.bytes().all(|byte| byte.is_ascii_graphic());
    valid.then(|| format!("{CONSOLE_PROJECT}{}{CONSOLE_FIRESTORE}", encode_id(project)))
}

// ----- what the interface reads ----------------------------------------------------------------

/// How an attribute was received.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AttributeState {
    /// A value FireCraft knows.
    Known,
    /// The answer did not hold it: "not known".
    Absent,
    /// The answer held its `…_UNSPECIFIED` value: "not known".
    Unspecified,
    /// A value this build does not know, or a database not listed (added by hand, on an
    /// emulator, gone): "not known".
    NotKnown,
}

/// An attribute of a database, as FS-001 shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AttributeView {
    /// How it was received.
    pub state: AttributeState,
    /// The value as the resource names it, when it is known; the value received, cleaned
    /// (SEC-128), when this build does not know it.
    pub value: Option<Shown>,
    /// The value FS-003 reads it as, when it was absent, unspecified or not known.
    pub read_as: Option<&'static str>,
}

impl AttributeView {
    /// An attribute that is not known.
    #[must_use]
    pub const fn not_known() -> Self {
        Self {
            state: AttributeState::NotKnown,
            value: None,
            read_as: None,
        }
    }

    fn of<T>(
        attribute: &Attribute<T>,
        name: fn(&T) -> StaticText,
        read_as: Option<StaticText>,
    ) -> Self {
        let (state, value) = match attribute {
            Attribute::Known(value) => {
                (AttributeState::Known, Some(Shown::of(name(value).as_str())))
            }
            Attribute::Absent => (AttributeState::Absent, None),
            Attribute::Unspecified => (AttributeState::Unspecified, None),
            Attribute::NotKnown(text) => (AttributeState::NotKnown, Some(text.cleaned().into())),
        };
        Self {
            state,
            value,
            read_as: read_as.map(StaticText::as_str),
        }
    }
}

/// Why a database must not open, as `firestore.databases.list` gives it (FS-003).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UnsupportedView {
    /// `firestore.database_unsupported`.
    pub code: &'static str,
    /// The property that decides it.
    pub property: Property,
    /// Its value as received: the value, `absent`, `unspecified` or `not_known`.
    pub value: &'static str,
    /// The value it was read as, when it was absent or unspecified.
    pub read_as: Option<&'static str>,
    /// An Enterprise database: its access mode can be changed after creation (KC-470).
    pub enterprise: bool,
}

impl UnsupportedView {
    /// The view of `unsupported`.
    #[must_use]
    pub fn of(unsupported: &Unsupported) -> Self {
        Self {
            code: DATABASE_UNSUPPORTED.as_str(),
            property: unsupported.property,
            value: unsupported.received.name().as_str(),
            read_as: unsupported.read_as.map(StaticText::as_str),
            enterprise: unsupported.edition == Edition::Enterprise,
        }
    }
}

/// One database of a connection, with the attributes of FS-001.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DatabaseView {
    /// The database ID.
    pub id: String,
    /// `databaseEdition`.
    pub edition: AttributeView,
    /// `type`.
    pub mode: AttributeView,
    /// `firestoreDataAccessMode`.
    pub firestore_access: AttributeView,
    /// `locationId`, cleaned; `None` when not known.
    pub location: Option<Shown>,
    /// `pointInTimeRecoveryEnablement`.
    pub point_in_time_recovery: AttributeView,
    /// The listing named it.
    pub listed: bool,
    /// The user added it by hand (CON-104).
    pub added_by_hand: bool,
    /// A listing of this session named it and this one does not: it has gone (CON-111).
    pub gone: bool,
    /// Whether it opens (FS-003): a database added by hand or on an emulator opens until its
    /// attributes are known (FS-004); one that has gone does not.
    pub opens: bool,
    /// Why it does not open, when FS-003 refuses it.
    pub unsupported: Option<UnsupportedView>,
}

impl DatabaseView {
    /// A database whose attributes are not known: added by hand, offered on an emulator, or gone.
    #[must_use]
    pub fn not_known(id: &str, added_by_hand: bool, gone: bool) -> Self {
        Self {
            id: id.to_owned(),
            edition: AttributeView::not_known(),
            mode: AttributeView::not_known(),
            firestore_access: AttributeView::not_known(),
            location: None,
            point_in_time_recovery: AttributeView::not_known(),
            listed: false,
            added_by_hand,
            gone,
            opens: !gone,
            unsupported: None,
        }
    }

    /// The view of a listed database and its judgement.
    #[must_use]
    pub fn listed(database: &ListedDatabase, judgement: &Judgement, added_by_hand: bool) -> Self {
        let read_as = |property: Property| {
            judgement
                .read_as
                .iter()
                .find(|note| note.property == property)
                .map(|note| note.read_as)
        };
        Self {
            id: database.name.database().to_owned(),
            edition: AttributeView::of(&database.edition, edition_of, read_as(Property::Edition)),
            mode: AttributeView::of(&database.mode, mode_name, read_as(Property::Mode)),
            firestore_access: AttributeView::of(
                &database.firestore_access,
                access_name,
                read_as(Property::FirestoreAccess),
            ),
            location: database
                .location
                .as_ref()
                .map(|location| location.cleaned().into()),
            point_in_time_recovery: AttributeView::of(
                &database.point_in_time_recovery,
                recovery_name,
                None,
            ),
            listed: true,
            added_by_hand,
            gone: false,
            opens: judgement.unsupported.is_none(),
            unsupported: judgement.unsupported.as_ref().map(UnsupportedView::of),
        }
    }
}
