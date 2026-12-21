//! The requests this crate sends: their hosts and paths, which are constants, and the identifiers
//! put into them, each checked against the characters its kind allows before it is.
//!
//! Every request is a `GET` of the real-project class (SEC-054, ARC-093) to a host of the egress
//! allow list. None carries a header: the token and the quota project are added by the
//! `HttpClient` the engine hands over (`firecraft_auth::driver`), never here.
//!
//! From M2 the requests of Firestore's data API ([`Request::FIRESTORE_DATA`]) are named here as
//! well, so that their refusals and failures name them; they are built by `crate::firestore`,
//! which addresses them to a database of a real project or of an emulator, with a JSON body where
//! the method takes one.

use std::fmt;

use firecraft_model::{Category, Error, StaticText, error_code, text};
use firecraft_ports::{DestinationClass, HttpRequest, Method, Url};

/// Firebase Management: the project listing (KC-010) and `projects.get` (KC-293).
pub const FIREBASE_MANAGEMENT_HOST: &str = "firebase.googleapis.com";
/// Cloud Firestore: the database listing (KC-011).
pub const FIRESTORE_HOST: &str = "firestore.googleapis.com";
/// Identity Toolkit: the user listing (KC-050).
pub const IDENTITY_TOOLKIT_HOST: &str = "identitytoolkit.googleapis.com";
/// Cloud Storage for Firebase: the buckets linked to Firebase (KC-013).
pub const FIREBASE_STORAGE_HOST: &str = "firebasestorage.googleapis.com";
/// Realtime Database management: the instance listing (KC-012).
pub const DATABASE_MANAGEMENT_HOST: &str = "firebasedatabase.googleapis.com";

/// The query parameter of the listing's page token (KC-010).
pub const PAGE_TOKEN_PARAMETER: &str = "pageToken";
/// The query parameter of the user listing's page size (KC-050).
pub const MAX_RESULTS_PARAMETER: &str = "maxResults";

/// The longest project ID or project number accepted: far above any Google issues, short enough
/// for a path and a command line.
const MAX_IDENTIFIER_LEN: usize = 128;

/// Which request was made: named in an error, in place of a permission the answer did not name
/// (CON-103).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Request {
    /// `GET https://firebase.googleapis.com/v1beta1/projects` (KC-010).
    ProjectList,
    /// `GET https://firebase.googleapis.com/v1beta1/projects/{project}` (KC-293).
    ProjectGet,
    /// `GET https://firestore.googleapis.com/v1/projects/{project}/databases` (KC-011).
    FirestoreDatabases,
    /// `GET https://identitytoolkit.googleapis.com/v1/projects/{project}/accounts:batchGet`
    /// (KC-050).
    AuthUsers,
    /// `GET https://firebasestorage.googleapis.com/v1beta/projects/{project}/buckets` (KC-013).
    LinkedBuckets,
    /// `GET https://firebasedatabase.googleapis.com/v1beta/projects/{number}/locations/-/instances`
    /// (KC-012).
    DatabaseInstances,
    /// `POST …/documents:listCollectionIds` or `…/documents/{document}:listCollectionIds`
    /// (KC-466): the IDs of the collections under the database root or a document.
    FirestoreCollectionIds,
    /// `GET …/documents/{collection}?showMissing=true` (KC-110, KC-465).
    FirestoreDocumentsList,
    /// `POST …/documents:batchGet` (KC-494): every read of a document by its name (FS-306).
    FirestoreBatchGet,
    /// `POST …/documents:commit` (KC-031, KC-476): every write (FS-087).
    FirestoreCommit,
    /// `POST …/documents:runQuery` or `…/documents/{document}:runQuery` (KC-033, KC-468): one
    /// page of a query.
    FirestoreRunQuery,
    /// `POST …/documents:runAggregationQuery` or `…/documents/{document}:runAggregationQuery`
    /// (KC-460): the aggregations of a query.
    FirestoreRunAggregationQuery,
}

impl Request {
    /// Every request.
    pub const ALL: [Self; 12] = [
        Self::ProjectList,
        Self::ProjectGet,
        Self::FirestoreDatabases,
        Self::AuthUsers,
        Self::LinkedBuckets,
        Self::DatabaseInstances,
        Self::FirestoreCollectionIds,
        Self::FirestoreDocumentsList,
        Self::FirestoreBatchGet,
        Self::FirestoreCommit,
        Self::FirestoreRunQuery,
        Self::FirestoreRunAggregationQuery,
    ];

    /// The requests of Firestore's data API (`crate::firestore`), each addressed to a database
    /// of a real project or of an emulator.
    pub const FIRESTORE_DATA: [Self; 6] = [
        Self::FirestoreCollectionIds,
        Self::FirestoreDocumentsList,
        Self::FirestoreBatchGet,
        Self::FirestoreCommit,
        Self::FirestoreRunQuery,
        Self::FirestoreRunAggregationQuery,
    ];

    /// The host the request goes to.
    #[must_use]
    pub const fn host(self) -> &'static str {
        match self {
            Self::ProjectList | Self::ProjectGet => FIREBASE_MANAGEMENT_HOST,
            Self::FirestoreDatabases
            | Self::FirestoreCollectionIds
            | Self::FirestoreDocumentsList
            | Self::FirestoreBatchGet
            | Self::FirestoreCommit
            | Self::FirestoreRunQuery
            | Self::FirestoreRunAggregationQuery => FIRESTORE_HOST,
            Self::AuthUsers => IDENTITY_TOOLKIT_HOST,
            Self::LinkedBuckets => FIREBASE_STORAGE_HOST,
            Self::DatabaseInstances => DATABASE_MANAGEMENT_HOST,
        }
    }

    /// The request's name, as its API's reference names the method: safe to show and to log,
    /// since it names no project.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::ProjectList => text!("firebase.projects.list"),
            Self::ProjectGet => text!("firebase.projects.get"),
            Self::FirestoreDatabases => text!("firestore.projects.databases.list"),
            Self::AuthUsers => text!("identitytoolkit.projects.accounts.batchGet"),
            Self::LinkedBuckets => text!("firebasestorage.projects.buckets.list"),
            Self::DatabaseInstances => text!("firebasedatabase.projects.locations.instances.list"),
            Self::FirestoreCollectionIds => {
                text!("firestore.projects.databases.documents.listCollectionIds")
            }
            Self::FirestoreDocumentsList => text!("firestore.projects.databases.documents.list"),
            Self::FirestoreBatchGet => text!("firestore.projects.databases.documents.batchGet"),
            Self::FirestoreCommit => text!("firestore.projects.databases.documents.commit"),
            Self::FirestoreRunQuery => text!("firestore.projects.databases.documents.runQuery"),
            Self::FirestoreRunAggregationQuery => {
                text!("firestore.projects.databases.documents.runAggregationQuery")
            }
        }
    }
}

/// A project ID that may be put into a path and into a command line a user will paste.
///
/// Accepted: a lower-case letter, then lower-case letters, digits, `-`, and the `.` and `:` of a
/// domain-scoped ID, at most 128 characters. Every one of them stands for itself in a URL path
/// and in the shells a user pastes into, so nothing a user typed can change the path or the
/// command.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ProjectId(String);

impl ProjectId {
    /// Checks `text`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `clients.project_id_invalid`; the text is not in the error.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let mut chars = text.chars();
        let first_is_letter = chars.next().is_some_and(|c| c.is_ascii_lowercase());
        let rest_allowed = chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | ':'));
        if first_is_letter && rest_allowed && text.len() <= MAX_IDENTIFIER_LEN {
            Ok(Self(text.to_owned()))
        } else {
            Err(Error::new(
                Category::InvalidInput,
                error_code!("clients.project_id_invalid"),
            ))
        }
    }

    /// The ID.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An identifier: not shown (SEC-041).
impl fmt::Debug for ProjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProjectId(<redacted>)")
    }
}

/// A project number (KC-293, KC-391): decimal digits only.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ProjectNumber(String);

impl ProjectNumber {
    /// Checks `text`: one to twenty decimal digits, the most an int64 has.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `clients.project_number_invalid`; the text is not in the error.
    pub fn parse(text: &str) -> Result<Self, Error> {
        if (1..=20).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit()) {
            Ok(Self(text.to_owned()))
        } else {
            Err(Error::new(
                Category::InvalidInput,
                error_code!("clients.project_number_invalid"),
            ))
        }
    }

    /// The number, as its digits.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An identifier: not shown (SEC-041).
impl fmt::Debug for ProjectNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProjectNumber(<redacted>)")
    }
}

/// The `GET` of `request` at `path` on its host, with `query` appended, of the real-project
/// class. Every part of `path` is a constant or a checked identifier; each query value is encoded
/// by the URL library.
pub(crate) fn get(
    request: Request,
    path: &str,
    query: &[(&str, &str)],
) -> Result<HttpRequest, Error> {
    let mut url = Url::parse(&format!("https://{}{path}", request.host()))
        .map_err(|_| Error::new(Category::Internal, error_code!("clients.url_invalid")))?;
    if !query.is_empty() {
        let mut pairs = url.query_pairs_mut();
        for (name, value) in query {
            pairs.append_pair(name, value);
        }
    }
    HttpRequest::new(DestinationClass::RealProject, Method::Get, url)
}

/// The path of `request` for `project`.
pub(crate) fn project_path(request: Request, project: &ProjectId) -> String {
    let project = project.as_str();
    match request {
        Request::ProjectList => String::from("/v1beta1/projects"),
        Request::ProjectGet => format!("/v1beta1/projects/{project}"),
        // The data requests are addressed by `crate::firestore`, which adds the database and the
        // path below it to this, their common root.
        Request::FirestoreDatabases
        | Request::FirestoreCollectionIds
        | Request::FirestoreDocumentsList
        | Request::FirestoreBatchGet
        | Request::FirestoreCommit
        | Request::FirestoreRunQuery
        | Request::FirestoreRunAggregationQuery => format!("/v1/projects/{project}/databases"),
        Request::AuthUsers => format!("/v1/projects/{project}/accounts:batchGet"),
        Request::LinkedBuckets => format!("/v1beta/projects/{project}/buckets"),
        // KC-012: the instance listing is written with the project number; see `number_path`.
        Request::DatabaseInstances => format!("/v1beta/projects/{project}/locations/-/instances"),
    }
}

/// The path of the instance listing for a project number (KC-012).
pub(crate) fn number_path(number: &ProjectNumber) -> String {
    format!("/v1beta/projects/{}/locations/-/instances", number.as_str())
}

#[cfg(test)]
mod tests {
    use super::{ProjectId, ProjectNumber, Request, get, number_path, project_path};
    use firecraft_model::Category;
    use firecraft_ports::{DestinationClass, EgressPolicy, Method};
    use firecraft_testkit::covers;

    #[test]
    fn only_ids_and_numbers_of_the_allowed_characters_are_taken() {
        covers!("CON-103", "SEC-041");
        for good in ["demo-project", "example.com:demo-project", "a", "p-123"] {
            assert_eq!(ProjectId::parse(good).unwrap().as_str(), good);
        }
        for bad in [
            "",
            "Demo",
            "1demo",
            "demo project",
            "demo/../x",
            "demo?x=1",
            "demo#x",
            "demo%2f",
            "demo;rm",
            "demo$(x)",
            "demo`x`",
            "demo\"x",
            "demo'x",
            "dé",
            &"a".repeat(129),
        ] {
            let error = ProjectId::parse(bad).unwrap_err();
            assert_eq!(error.category(), Category::InvalidInput, "{bad:?}");
            assert_eq!(error.code().as_str(), "clients.project_id_invalid");
        }
        assert!(ProjectNumber::parse("123456789012").is_ok());
        for bad in ["", "12a", "-1", "1 2", &"1".repeat(21)] {
            assert!(ProjectNumber::parse(bad).is_err(), "{bad:?}");
        }
        let shown = format!(
            "{:?} {:?}",
            ProjectId::parse("demo-project").unwrap(),
            ProjectNumber::parse("123456789012").unwrap()
        );
        assert!(
            !shown.contains("demo") && !shown.contains("1234"),
            "{shown}"
        );
    }

    #[test]
    fn every_request_is_a_get_of_the_real_project_class_to_an_allowed_host() {
        covers!("ARC-093", "SEC-054");
        let project = ProjectId::parse("demo-project").unwrap();
        let number = ProjectNumber::parse("123456789012").unwrap();
        for request in Request::ALL {
            let path = if request == Request::DatabaseInstances {
                number_path(&number)
            } else {
                project_path(request, &project)
            };
            let built = get(request, &path, &[]).unwrap();
            assert_eq!(built.method(), Method::Get);
            assert_eq!(built.class(), DestinationClass::RealProject);
            assert!(built.headers().is_empty(), "{request:?} carries a header");
            let destination = EgressPolicy::fixed().check(built.url()).unwrap();
            assert_eq!(destination.class(), DestinationClass::RealProject);
            assert_eq!(built.url().host_str(), Some(request.host()));
        }
        // A query value is encoded by the URL library, never pasted into the URL.
        let built = get(
            Request::ProjectList,
            "/v1beta1/projects",
            &[("pageToken", "a&b=c#d")],
        )
        .unwrap();
        assert_eq!(built.url().query(), Some("pageToken=a%26b%3Dc%23d"));
    }
}
