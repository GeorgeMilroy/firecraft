//! What a refused or failed request to Firestore says, and what to do about it (ARC-050).

use firecraft_engine::connections::view::{Shown, UNKNOWN};
use firecraft_engine::firestore::databases::{AttributeView, DatabaseView, Property};
use firecraft_i18n::tr;
use firecraft_model::firestore::{DEFAULT_DATABASE_ID, DatabaseIdRule, check_database_id};
use firecraft_model::{Category, Error, FactValue};

use crate::app::view::{ErrorReport, cancelled, report};
use crate::wire;

/// What was asked for, which decides what helps when it is refused.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sought {
    /// A list of names.
    Listing,
    /// A page of the documents of a collection or of a query, which has a page size and a query.
    Page,
    /// Documents by their names.
    Documents,
    /// One document by its name.
    Document,
    /// A total over a query.
    Totals,
    Databases,
    /// A change, which needs the permission named.
    Change(&'static str),
}

impl Sought {
    /// The permission that it needs (KC-275).
    const fn permission(self) -> &'static str {
        match self {
            Self::Listing | Self::Page | Self::Totals => wire!("datastore.entities.list"),
            Self::Documents | Self::Document => wire!("datastore.entities.get"),
            Self::Databases => wire!("datastore.databases.list"),
            Self::Change(permission) => permission,
        }
    }

    /// What to do when its answer cannot be read.
    fn after_unreadable(self) -> String {
        match self {
            Self::Listing | Self::Page => after_unreadable(),
            // A total too has a value of a kind that is not known only from the documents.
            Self::Documents | Self::Document | Self::Totals => tr!(
                "The answer holds something that this version of FireCraft cannot read, such as a \
                 value of a kind it does not know. Choose Try again once that document has been \
                 changed, or after an update of FireCraft."
            ),
            Self::Databases | Self::Change(_) => tr!(
                "The answer is not what FireCraft asked for. Choose Try again. If it stays so, look \
                 for an update of FireCraft."
            ),
        }
    }
}

/// What to do about an answer above the limit of SEC-061, where `asked` leaves something to do.
pub(super) fn after_too_large(error: &Error, asked: Sought) -> Option<String> {
    if error.code().as_str() != wire!("http.body_too_large") {
        return None;
    }
    match asked {
        Sought::Document => Some(tr!(
            "This document is too large to be shown here. To see a part of it, query its \
             collection and have the query return only some fields."
        )),
        Sought::Page => Some(tr!(
            "The documents of this page are too large to be read together. Set a smaller page \
             size in the menu of the tab, or have the query return fewer fields."
        )),
        _ => None,
    }
}

/// The report of `error`, met while doing `what`, which asked for `asked`.
pub(super) fn refusal(error: &Error, what: &str, asked: Sought) -> ErrorReport {
    if error.category() == Category::Cancelled {
        let mut report = cancelled(what);
        report.next_step = tr!("Choose Try again to read it.");
        return report;
    }
    let mut report = report(error, what);
    if let Some(next) = next_step(error, asked) {
        report.next_step = next;
    }
    report
}

/// Whether `code` says that an answer holds what this version cannot read (SEC-061).
pub(super) fn is_unreadable(code: &str) -> bool {
    code == wire!("clients.answer_unexpected")
}

/// Whether an answer came all the same where a read ended in `error`: it was too large, or is not one
/// that can be read here. What it held was read, and is counted.
pub(super) fn has_arrived(error: &Error) -> bool {
    let code = error.code().as_str();
    is_unreadable(code) || code == wire!("http.body_too_large")
}

/// What to do about a page that was refused. A document that only holds what is not known here
/// refuses none.
pub(super) fn after_unreadable() -> String {
    tr!(
        "The answer is not what FireCraft asked for: it is broken or too large, or holds a document \
         without a name, or from another place. Choose Try again. If it stays so, ask for fewer \
         documents at a time, or look for an update of FireCraft."
    )
}

fn next_step(error: &Error, asked: Sought) -> Option<String> {
    let code = error.code().as_str();
    if let Some(next) = after_too_large(error, asked) {
        return Some(next);
    }
    Some(if is_unreadable(code) {
        asked.after_unreadable()
    } else if code == wire!("google.service_disabled") {
        tr!("Enable the Cloud Firestore API for this project, then try again.")
    } else if code == wire!("firestore.database_not_found") {
        tr!("No database with this ID. Check the ID, or choose another database.")
    } else if code == wire!("firestore.no_emulator") {
        no_emulator()
    } else if code == UNKNOWN.as_str() {
        tr!("Its connection cannot be read, or it is not saved any more.")
    } else if code == wire!("firestore.database_unsupported") {
        let fact = |name: &str| match error.fact(name) {
            Some(FactValue::Static(text)) => text.as_str(),
            _ => "",
        };
        let read_as = Some(fact(wire!("read_as"))).filter(|text| !text.is_empty());
        let enterprise = fact(wire!("edition")) == wire!("enterprise");
        unsupported_words(
            fact(wire!("property")),
            fact(wire!("value")),
            read_as,
            enterprise,
        )
    } else {
        match error.category() {
            Category::Permission => tr!(
                "The account needs the permission {permission} in this project. Ask an owner of \
                 the project for a role that holds it.",
                permission = asked.permission()
            ),
            Category::Auth => tr!("Open the overview of the connection to mend its credential."),
            Category::Network => tr!("Nothing answered. Check the connection, then try again."),
            Category::Quota => {
                tr!("The project's quota was reached. Wait a moment, then try again.")
            }
            Category::NotFound => tr!("It is not there any more. Refresh what listed it."),
            _ => return None,
        }
    })
}

/// Why a connection to emulators offers no Firestore.
#[must_use]
pub fn no_emulator() -> String {
    tr!(
        "This connection names no Firestore emulator. Start one, or add its address in the \
         connection's settings."
    )
}

fn unsupported_words(
    property: &str,
    value: &str,
    read_as: Option<&str>,
    enterprise: bool,
) -> String {
    let sentence = match read_as {
        Some(read_as) => tr!(
            "Its {property} is {value}, read as {read_as}. FireCraft opens only Firestore \
             databases with Firestore data access enabled.",
            property = property,
            value = value,
            read_as = read_as
        ),
        None => tr!(
            "Its {property} is {value}. FireCraft opens only Firestore databases with Firestore \
             data access enabled.",
            property = property,
            value = value
        ),
    };
    if enterprise {
        tr!(
            "{sentence} The access mode of an Enterprise database can be changed after it was \
             created.",
            sentence = sentence
        )
    } else {
        sentence
    }
}

/// Why `database` does not open, or none when it does (FS-003, CON-111).
#[must_use]
pub fn shut(database: &DatabaseView) -> Option<String> {
    if let Some(unsupported) = &database.unsupported {
        return Some(unsupported_words(
            Property::name(unsupported.property).as_str(),
            unsupported.value,
            unsupported.read_as,
            unsupported.enterprise,
        ));
    }
    (database.gone || !database.opens).then(|| tr!("The project no longer lists this database."))
}

/// Why `id` cannot be the ID of a database (FS-004), or none when it can. Nothing is sent.
#[must_use]
pub fn typed_problem(id: &str) -> Option<String> {
    if id == default_id() {
        return None;
    }
    Some(match check_database_id(id).err()? {
        DatabaseIdRule::Length => tr!("A database ID has 4 to 63 characters."),
        DatabaseIdRule::Character => {
            tr!("A database ID holds only lower-case letters, digits and hyphens.")
        }
        DatabaseIdRule::Start => tr!("A database ID begins with a letter."),
        DatabaseIdRule::End => tr!("A database ID ends with a letter or a digit."),
        DatabaseIdRule::Uuid => tr!("A database ID may not have the shape of a UUID."),
    })
}

/// The ID of the database every project may have.
#[must_use]
pub const fn default_id() -> &'static str {
    DEFAULT_DATABASE_ID
}

/// The attribute `value` of a database in words; `not known` where nothing told it (FS-001).
#[must_use]
pub fn attribute(value: Option<&Shown>, read_as: Option<&str>) -> String {
    match (value, read_as) {
        (Some(value), _) => plainly(&value.details).unwrap_or_else(|| value.shown.clone()),
        (None, Some(read_as)) => tr!(
            "not known, read as {value}",
            value = plainly(read_as).unwrap_or_else(|| read_as.to_owned())
        ),
        (None, None) => tr!("not known"),
    }
}

/// The name of a value that a database's attributes may have (KC-040), when it is a known one.
fn plainly(value: &str) -> Option<String> {
    let value = value.to_ascii_lowercase();
    Some(if value == wire!("standard") {
        tr!("Standard")
    } else if value == wire!("enterprise") {
        tr!("Enterprise")
    } else if value == wire!("firestore_native") {
        tr!("Native mode")
    } else if value == wire!("datastore_mode") {
        tr!("Datastore mode")
    } else if [
        wire!("data_access_mode_enabled"),
        wire!("point_in_time_recovery_enabled"),
    ]
    .contains(&value.as_str())
    {
        tr!("On")
    } else if [
        wire!("data_access_mode_disabled"),
        wire!("point_in_time_recovery_disabled"),
    ]
    .contains(&value.as_str())
    {
        tr!("Off")
    } else {
        return None;
    })
}

/// The attributes of `database` with their names, in the order of FS-001.
#[must_use]
pub fn attributes(database: &DatabaseView) -> Vec<(String, String)> {
    let of = |view: &AttributeView| attribute(view.value.as_ref(), view.read_as);
    vec![
        (tr!("Edition"), of(&database.edition)),
        (tr!("Mode"), of(&database.mode)),
        (tr!("Firestore data access"), of(&database.firestore_access)),
        (tr!("Location"), attribute(database.location.as_ref(), None)),
        (
            tr!("Point-in-time recovery"),
            of(&database.point_in_time_recovery),
        ),
    ]
}

/// The attributes of `database` that tell it from another, on one line; none when nothing is
/// known of it.
#[must_use]
pub fn in_short(database: &DatabaseView) -> Option<String> {
    let known: Vec<String> = [
        database.edition.value.as_ref(),
        database.mode.value.as_ref(),
        database.location.as_ref(),
    ]
    .into_iter()
    .flatten()
    .map(|value| attribute(Some(value), None))
    .collect();
    (!known.is_empty()).then(|| known.join(" · "))
}
