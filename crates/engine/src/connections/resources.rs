//! What a connection knows of its resources (SEC-027, SEC-110, CON-040, CON-042, CON-104): the
//! scope its credential reaches, the resources the user added by hand, the read-only marks, and
//! the project number.
//!
//! - [`scope_of`] is the one place a record becomes the [`ResourceScope`] that
//!   [`Joined`](super::join::Joined) hands the driver, which attaches it with the token (SEC-027).
//!   A resource-set entry marked "from a file" is left out: it admits nothing until discovery on
//!   this device returns it or the user confirms it by name, which changes its mark (LOC-070,
//!   LOC-071, SEC-065).
//! - [`instance_host`], [`check_bucket`], [`check_instance_name`] and [`check_database`] read
//!   what the user typed for a resource (CON-042, FS-004, KC-522).
//! - [`project_number`] reads the number once, when it is first needed, from Firebase Management
//!   `projects.get` with the read-only scope `firebase.readonly` (CON-040, KC-293), and keeps it
//!   in the record (`projectNumber`, LOC-070).

use firecraft_clients::firestore::{Destination, FirestoreDatabase};
use firecraft_clients::{ClientError, ProjectId};
use firecraft_model::{Category, Error, ErrorCode, error_code, text};
use firecraft_ports::{Destination as Reached, EgressPolicy, ResourceScope};
use firecraft_store::records::{
    ConnectionRecord, Method, ProjectNumber, RecordId, ResourceKind, ResourceMark, ResourceSetKind,
};

use super::join::{Joined, Quota};
use super::texts::resource_name_fault;
use super::{access, uses::UseNote};
use crate::local::Local;
use crate::spec::StoreNeed;

/// An instance's address that is not an `https` address of a Realtime Database instance host on
/// the egress allow list (CON-042, SEC-020).
pub const NOT_AN_INSTANCE: ErrorCode = error_code!("connections.resources.not_an_instance");

/// A bucket's or an instance's name that cannot be one: empty, too long, or holding a character
/// that is not one of its kind's (CON-042).
pub const NAME_INVALID: ErrorCode = error_code!("connections.resources.name_invalid");

/// The resource was already added by hand (CON-042, CON-104).
pub const ALREADY_ADDED: ErrorCode = error_code!("connections.resources.already_added");

/// The resource was not added by hand, so there is nothing to remove (CON-104).
pub const NOT_ADDED: ErrorCode = error_code!("connections.resources.not_added");

/// The answer of `projects.get` gave a number that is not one (CON-040).
pub const NUMBER_UNREADABLE: ErrorCode = error_code!("connections.resources.number_unreadable");

/// The suffixes of a Realtime Database instance's host on the egress allow list (SEC-020).
const INSTANCE_SUFFIXES: [&str; 2] = [".firebaseio.com", ".firebasedatabase.app"];

/// The longest bucket name taken: far above any Cloud Storage gives, short enough for a path and
/// a command line.
const MAX_BUCKET_NAME_LEN: usize = 222;

/// The scope of `record`'s credential (SEC-027): its project, its number once known, and the
/// entries of its resource set found by discovery or added and confirmed by the user. An entry
/// from a file admits nothing (LOC-070, SEC-065).
#[must_use]
pub(crate) fn scope_of(record: &ConnectionRecord) -> ResourceScope {
    let mut scope = ResourceScope::project(record.project_id.clone());
    if let Some(number) = &record.project_number {
        scope = scope.with_number(number.as_str());
    }
    for entry in &record.resource_set {
        if entry.mark == ResourceMark::FromFile {
            continue;
        }
        scope = match entry.kind {
            ResourceSetKind::DatabaseInstance => scope.with_instance_host(&entry.name),
            ResourceSetKind::Bucket => scope.with_bucket(entry.name.clone()),
        };
    }
    scope
}

/// The name of the Realtime Database instance at `host`: its first label (KC-012), as in
/// `demo-db` of `demo-db.europe-west1.firebasedatabase.app`.
#[must_use]
pub(crate) fn instance_name(host: &str) -> &str {
    host.split('.').next().unwrap_or_default()
}

/// The host of the instance whose address the user typed (CON-042): an `https` address that the
/// egress allow list admits, whose host is a Realtime Database instance's, with no path beyond
/// `/`, no query and no fragment. The host is given as the URL parser normalized it.
///
/// # Errors
///
/// `InvalidInput` with [`NOT_AN_INSTANCE`]; nothing of the text is in the error.
pub(crate) fn instance_host(address: &str) -> Result<String, Error> {
    let refused = || Error::new(Category::InvalidInput, NOT_AN_INSTANCE);
    let (url, reached) = EgressPolicy::fixed()
        .parse(address)
        .map_err(|_| refused())?;
    let host = url.host_str().unwrap_or_default();
    let instance = reached == Reached::AllowListed
        && url.scheme() == "https"
        && INSTANCE_SUFFIXES
            .iter()
            .any(|suffix| host.ends_with(suffix))
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none();
    if instance {
        Ok(host.to_owned())
    } else {
        Err(refused())
    }
}

/// Checks a Realtime Database instance's name, as a mark names it (SEC-110): a DNS label, as the
/// first label of the instance's host is.
///
/// # Errors
///
/// `InvalidInput` with [`NAME_INVALID`].
pub(crate) fn check_instance_name(name: &str) -> Result<(), Error> {
    let bytes = name.as_bytes();
    let label = (1..=63).contains(&bytes.len())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    if label {
        Ok(())
    } else {
        Err(Error::new(Category::InvalidInput, NAME_INVALID))
    }
}

/// Checks a bucket's name (CON-042). It is sent as one percent-encoded path segment, so no text
/// can reach another path; what is refused is what cannot be a name at all: one that no resource
/// can have (SEC-128), one over [`MAX_BUCKET_NAME_LEN`] bytes, or one holding a `/`.
///
/// # Errors
///
/// `InvalidInput` with [`NAME_INVALID`] and the fact `rule`: `empty`, `hidden_character`, `spaces`,
/// `marks` with the `limit` of those on one character, `too_long` with the `limit`, or `slash`.
pub(crate) fn check_bucket(name: &str) -> Result<(), Error> {
    let fault = if name.len() > MAX_BUCKET_NAME_LEN {
        Some((text!("too_long"), Some(MAX_BUCKET_NAME_LEN)))
    } else if name.contains('/') {
        Some((text!("slash"), None))
    } else {
        resource_name_fault(name)
    };
    let Some((rule, limit)) = fault else {
        return Ok(());
    };
    let refused = Error::new(Category::InvalidInput, NAME_INVALID).with_fact(text!("rule"), rule);
    Err(match limit {
        Some(limit) => refused.with_fact(text!("limit"), limit),
        None => refused,
    })
}

/// Checks a Firestore database ID against KC-522 (FS-004), as the Firestore client does before
/// it writes one into an address.
///
/// # Errors
///
/// `InvalidInput` with `firestore.database_id_invalid` and the fact `rule`; the record's project
/// ID's own refusal when it is not one.
pub(crate) fn check_database(record: &ConnectionRecord, id: &str) -> Result<(), Error> {
    let project = ProjectId::parse(&record.project_id)?;
    FirestoreDatabase::new(&project, id, Destination::Google).map(|_| ())
}

/// Checks the name of a resource of `kind`, as a mark or a removal names it.
///
/// # Errors
///
/// As [`check_database`], [`check_instance_name`] and [`check_bucket`].
pub(crate) fn check_name(
    record: &ConnectionRecord,
    kind: ResourceKind,
    name: &str,
) -> Result<(), Error> {
    match kind {
        ResourceKind::FirestoreDatabase => check_database(record, name),
        ResourceKind::DatabaseInstance => check_instance_name(name),
        ResourceKind::Bucket => check_bucket(name),
    }
}

/// The project number of the saved connection `id` (CON-040): the one its record keeps, or, the
/// first time it is needed, the one Firebase Management `projects.get` answers, read with the
/// read-only scope `firebase.readonly` (KC-293) and kept in the record (`projectNumber`, LOC-070).
/// An emulator connection never asks, and has none. The store is not held while the request
/// runs; the number is kept only if the connection is still there, of the same project, and
/// still has none.
///
/// A later command that needs the number (the Realtime Database listing, CON-041) calls this.
///
/// # Errors
///
/// The store's error; `connections.unknown` when the connection is not saved; the network's
/// refusal when the program has none; the refusal or failure of `projects.get`, which changes
/// nothing; `Internal` with [`NUMBER_UNREADABLE`] for a number the record cannot hold.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the command that needs it comes with CON-041")
)]
pub(crate) async fn project_number(
    local: &Local,
    id: &RecordId,
) -> Result<Option<ProjectNumber>, Error> {
    let record = {
        let mut slot = local.hold(StoreNeed::Open).await?;
        local.read_connections(&mut slot).await?;
        crate::commands::connections::saved(&mut slot, id)?.record
    };
    if record.method == Method::Emulator {
        return Ok(None);
    }
    if let Some(number) = record.project_number {
        return Ok(Some(number));
    }
    let net = local.net();
    let network = crate::commands::connections::network(net)?;
    let project = ProjectId::parse(&record.project_id)?;
    let joined = Joined {
        driver: (*net.driver).clone(),
        http: network.http,
        connection: record.id.clone(),
        access: access(&record),
        quota: Quota::of(&record),
        gate: net.gates.of(&record.id, record.request_concurrency),
        uses: Some(UseNote::of(net)),
        scope: scope_of(&record),
    };
    let read = firecraft_clients::project_number(&joined, &project)
        .await
        .map_err(|failure: ClientError| failure.error())?;
    let number = ProjectNumber::parse(read.as_str())
        .ok_or_else(|| Error::new(Category::Internal, NUMBER_UNREADABLE))?;
    let mut slot = local.hold(StoreNeed::Open).await?;
    local.read_connections(&mut slot).await?;
    let (store, keeper, book) = slot.connections()?;
    let Some(held) = book.entries.get_mut(id) else {
        return Ok(Some(number));
    };
    if held.record.project_id != record.project_id || held.record.project_number.is_some() {
        return Ok(held.record.project_number.clone().or(Some(number)));
    }
    let mut kept = held.record.clone();
    kept.project_number = Some(number.clone());
    keeper
        .save_connections(store, vec![(id.clone(), kept.clone())])
        .await?;
    held.record = kept;
    drop(slot);
    local.changed(|changes| {
        changes.connections.changed.insert(id.as_str().to_owned());
    });
    Ok(Some(number))
}

#[cfg(test)]
mod tests;
