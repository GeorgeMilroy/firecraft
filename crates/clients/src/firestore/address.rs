//! Every address of a Firestore request, built by one function ([`address`]) as FS-306 says.
//!
//! - The root is `https://firestore.googleapis.com` for a real database and the emulator's own
//!   address for an emulator, as the connection holds it; the class of the request (SEC-054,
//!   ARC-093) follows the destination, never the URL.
//! - The project ID and the database ID are written as they are: both are checked to hold only
//!   characters that stand for themselves in a path ([`crate::ProjectId`], KC-522).
//! - Each document or collection ID is percent-encoded byte by byte, every byte but the ASCII
//!   letters, digits and `-._~` ([`encode_id`]), so that `+` is sent as `%2B` and `é` as
//!   `%C3%A9`. An ID that is exactly `.` or `..` cannot be addressed, since a URL reads it as a
//!   step of the path; KC-517 refuses both, and so does this function.
//! - A query value is encoded by the URL library.
//! - An address the destination would not serve is refused before anything is sent, with
//!   [`ADDRESS_TOO_LONG`]: to an emulator, a request line (the method, a space, the address from
//!   its first `/`, and ` HTTP/1.1`) above [`EMULATOR_REQUEST_LINE_LIMIT`] bytes, which the
//!   emulator answers with a bare 404 (KC-619); to a real database, an address above the
//!   16 KiB the egress policy accepts (SEC-020, KC-620).

use firecraft_model::firestore::{CollectionPath, DatabaseName, DocumentPath};
use firecraft_model::{Category, Error, ErrorCode, error_code, text};
use firecraft_ports::egress::MAX_URL_LEN;
use firecraft_ports::{DestinationClass, HttpRequest, Method, Url};

use super::{Destination, FirestoreDatabase};
use crate::request::{FIRESTORE_HOST, ProjectId};

/// An address the destination would not serve (FS-306): `Unsupported`, with the facts `limit`
/// (bytes) and `destination` (`emulator` or `google`).
pub const ADDRESS_TOO_LONG: ErrorCode = error_code!("firestore.address_too_long");

/// The longest request line the Firestore emulator serves (KC-619).
pub const EMULATOR_REQUEST_LINE_LIMIT: usize = 4096;

/// A document or collection ID that a URL would read as a step of the path (`.` or `..`).
pub const ADDRESS_INVALID: ErrorCode = error_code!("firestore.address_invalid");

/// The method and path of every request this module can address to an emulator, `{…}` standing
/// for a project, a database or one encoded ID (no `/`), and `{path}` for an encoded path of one
/// or more IDs. The test of SEC-060 checks each against CON-128's list, and the client's tests
/// check that every request it builds for an emulator is one of these.
pub const EMULATOR_REQUESTS: [(Method, &str); 9] = [
    (
        Method::Post,
        "/v1/projects/{p}/databases/{d}/documents:listCollectionIds",
    ),
    (
        Method::Post,
        "/v1/projects/{p}/databases/{d}/documents/{path}:listCollectionIds",
    ),
    (
        Method::Get,
        "/v1/projects/{p}/databases/{d}/documents/{path}",
    ),
    (
        Method::Post,
        "/v1/projects/{p}/databases/{d}/documents:batchGet",
    ),
    (
        Method::Post,
        "/v1/projects/{p}/databases/{d}/documents:commit",
    ),
    (
        Method::Post,
        "/v1/projects/{p}/databases/{d}/documents:runQuery",
    ),
    (
        Method::Post,
        "/v1/projects/{p}/databases/{d}/documents/{path}:runQuery",
    ),
    (
        Method::Post,
        "/v1/projects/{p}/databases/{d}/documents:runAggregationQuery",
    ),
    (
        Method::Post,
        "/v1/projects/{p}/databases/{d}/documents/{path}:runAggregationQuery",
    ),
];

/// What a request addresses.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Target<'a> {
    /// The databases of a project (KC-011).
    Databases(&'a ProjectId),
    /// A method of the database's root, `documents:{verb}`.
    Root(&'a FirestoreDatabase, &'static str),
    /// A method of a document, `documents/{path}:{verb}`.
    Document(&'a FirestoreDatabase, &'a DocumentPath, &'static str),
    /// A collection, `documents/{path}`.
    Collection(&'a FirestoreDatabase, &'a CollectionPath),
}

/// `id` with every byte but the ASCII letters, digits and `-._~` written as `%XX` in upper-case
/// hexadecimal (FS-306), a character outside ASCII as its UTF-8 bytes.
#[must_use]
pub fn encode_id(id: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(id.len());
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            for nibble in [byte >> 4, byte & 0x0f] {
                let digit = HEX.get(usize::from(nibble)).copied().unwrap_or(b'0');
                out.push(char::from(digit));
            }
        }
    }
    out
}

/// `/v1/projects/{p}/databases/{d}/documents`.
fn documents_root(database: &DatabaseName) -> String {
    format!("/v1/{}/documents", database.format())
}

/// The encoded path of `segments`, each preceded by `/`.
fn encoded(segments: &[String]) -> Result<String, Error> {
    let mut out = String::new();
    for segment in segments {
        if segment == "." || segment == ".." {
            return Err(Error::new(Category::InvalidInput, ADDRESS_INVALID)
                .with_fact(text!("rule"), text!("dot_segment")));
        }
        out.push('/');
        out.push_str(&encode_id(segment));
    }
    Ok(out)
}

/// The destination and the path of `target`.
fn destination_and_path<'a>(target: Target<'a>) -> Result<(&'a Destination, String), Error> {
    static GOOGLE: Destination = Destination::Google;
    Ok(match target {
        Target::Databases(project) => (
            &GOOGLE,
            format!("/v1/projects/{}/databases", project.as_str()),
        ),
        Target::Root(database, verb) => (
            database.destination(),
            format!("{}{verb}", documents_root(database.name())),
        ),
        Target::Document(database, path, verb) => (
            database.destination(),
            format!(
                "{}{}{verb}",
                documents_root(database.name()),
                encoded(path.segments())?
            ),
        ),
        Target::Collection(database, path) => (
            database.destination(),
            format!(
                "{}{}",
                documents_root(database.name()),
                encoded(path.segments())?
            ),
        ),
    })
}

/// The request `method` to `target` with the query `query`, of the class of its destination,
/// with no header and no body.
///
/// # Errors
///
/// [`ADDRESS_TOO_LONG`] (`Unsupported`) for an address the destination would not serve;
/// [`ADDRESS_INVALID`] (`InvalidInput`) for an ID of `.` or `..`; `clients.url_invalid`
/// (`Internal`) should the URL library read the address differently from how it was written.
pub(crate) fn address(
    method: Method,
    target: Target<'_>,
    query: &[(&str, &str)],
) -> Result<HttpRequest, Error> {
    let (destination, path) = destination_and_path(target)?;
    let (mut url, class) = match destination {
        Destination::Google => (
            Url::parse(&format!("https://{FIRESTORE_HOST}{path}")).map_err(|_| url_invalid())?,
            DestinationClass::RealProject,
        ),
        Destination::Emulator(emulator) => (emulator.url(&path)?, DestinationClass::Emulator),
    };
    if !query.is_empty() {
        let mut pairs = url.query_pairs_mut();
        for (name, value) in query {
            pairs.append_pair(name, value);
        }
    }
    // The URL library must have kept every byte of the path as written.
    if url.path() != path {
        return Err(url_invalid());
    }
    check_length(method, &url, destination)?;
    HttpRequest::new(class, method, url)
}

/// The length of the request line of `method` to `url`: the method, a space, the address from
/// its first `/`, and ` HTTP/1.1` (FS-306).
#[must_use]
pub fn request_line_len(method: Method, url: &Url) -> usize {
    let query = url.query().map_or(0, |query| query.len().saturating_add(1));
    method
        .as_str()
        .len()
        .saturating_add(1)
        .saturating_add(url.path().len())
        .saturating_add(query)
        .saturating_add(" HTTP/1.1".len())
}

fn check_length(method: Method, url: &Url, destination: &Destination) -> Result<(), Error> {
    let (length, limit, named) = match destination {
        Destination::Emulator(_) => (
            request_line_len(method, url),
            EMULATOR_REQUEST_LINE_LIMIT,
            text!("emulator"),
        ),
        Destination::Google => (url.as_str().len(), MAX_URL_LEN, text!("google")),
    };
    if length > limit {
        return Err(Error::new(Category::Unsupported, ADDRESS_TOO_LONG)
            .with_fact(text!("limit"), limit)
            .with_fact(text!("destination"), named));
    }
    Ok(())
}

fn url_invalid() -> Error {
    Error::new(Category::Internal, error_code!("clients.url_invalid"))
}
