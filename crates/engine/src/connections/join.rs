//! The join between the clients and the token driver: the one `HttpClient` the engine hands to
//! a client call for a connection.
//!
//! The clients send plain requests and know no token (`firecraft_clients`); the driver attaches
//! one and renews it (`firecraft_auth::driver`). [`Joined`] knows the connection, its access
//! and its quota project, finds the scope a request needs from the table of spec 005 section 4
//! by the request's host (CON-013, SEC-008), and asks the driver to send. Everything the driver
//! guarantees is kept, because the request goes through it unchanged: a token goes only with a
//! request of the real-project class (SEC-020 to SEC-028, SEC-054), `x-goog-user-project` only
//! where the kind of credential asks for it (CON-023), and one retry after a 401 (CON-052).
//! A request to a host of no row of the table is refused before any token is obtained.
//!
//! [`Joined::scope`] is the connection's scope (SEC-027): its project, its number once known and
//! its resource set, made by [`resources::scope_of`](super::resources::scope_of) from the record,
//! or [`ResourceScope::account`] for a listing made before any project is chosen (CON-024). The
//! driver attaches it in the step that attaches the token, so every request a client sends
//! through a `Joined`, and every redirect hop of it that still carries the token, is refused by
//! the HTTP port outside the connection's project and resource set.

use std::sync::Arc;

use firecraft_auth::attach::QuotaProject as Attached;
use firecraft_auth::driver::TokenDriver;
use firecraft_auth::{Access, ScopeNeed, scopes_for};
use firecraft_clients::request::{
    DATABASE_MANAGEMENT_HOST, FIREBASE_MANAGEMENT_HOST, FIREBASE_STORAGE_HOST, FIRESTORE_HOST,
    IDENTITY_TOOLKIT_HOST,
};
use firecraft_model::{Category, Error, ErrorCode, error_code};
use firecraft_ports::{
    BoxFuture, DestinationClass, HttpClient, HttpRequest, HttpResponse, ResourceScope,
};
use firecraft_store::records::{ConnectionRecord, RecordId, UserProject};

use super::limit::Gate;
use super::uses::UseNote;

/// A request to a host that no row of the scope table names: no token is asked for it.
pub const UNKNOWN_SERVICE: ErrorCode = error_code!("connections.join.unknown_service");

/// A request of a real project's connection that is not of the real-project class, such as one to
/// this machine: refused before any token is asked for it (SEC-054, ARC-093).
pub const WRONG_CLASS: ErrorCode = error_code!("connections.join.wrong_class");

/// The Cloud Storage JSON API, for objects (KC-295).
const STORAGE_HOST: &str = "storage.googleapis.com";

/// The row of the scope table a request to `host` needs (spec 005 section 4).
#[must_use]
pub fn scope_need(host: &str) -> Option<ScopeNeed> {
    match host {
        FIREBASE_MANAGEMENT_HOST => Some(ScopeNeed::FirebaseProjects),
        FIRESTORE_HOST => Some(ScopeNeed::Firestore),
        IDENTITY_TOOLKIT_HOST => Some(ScopeNeed::Authentication),
        FIREBASE_STORAGE_HOST => Some(ScopeNeed::StorageBuckets),
        DATABASE_MANAGEMENT_HOST => Some(ScopeNeed::RealtimeDatabaseInstances),
        STORAGE_HOST => Some(ScopeNeed::StorageObjects),
        _ if host.ends_with(".firebaseio.com") || host.ends_with(".firebasedatabase.app") => {
            Some(ScopeNeed::RealtimeDatabaseData)
        }
        _ => None,
    }
}

/// The quota project a connection's requests name (CON-023, CON-024).
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Quota {
    /// None is chosen yet: the listing of an account's projects (CON-024).
    NotChosen,
    /// This project.
    Project(String),
    /// The connection chose to send none.
    NoneChosen,
}

impl Quota {
    /// The quota project of `record`'s requests.
    pub(crate) fn of(record: &ConnectionRecord) -> Self {
        match &record.user_project {
            UserProject::ConnectionProject => Self::Project(record.project_id.clone()),
            UserProject::Project(project) => Self::Project(project.clone()),
            UserProject::NoHeader => Self::NoneChosen,
        }
    }

    fn attached(&self) -> Attached<'_> {
        match self {
            Self::NotChosen => Attached::NotChosen,
            Self::Project(project) => Attached::Project(project),
            Self::NoneChosen => Attached::NoneChosen,
        }
    }
}

/// The `HttpClient` of one connection's client calls.
pub(crate) struct Joined {
    pub(crate) driver: TokenDriver<RecordId>,
    pub(crate) http: Arc<dyn HttpClient>,
    pub(crate) connection: RecordId,
    pub(crate) access: Access,
    pub(crate) quota: Quota,
    /// The connection's gate: at most its `request_concurrency` requests in flight (ARC-044). A
    /// request holds its place through the token it waits for, its one retry after a 401 and the
    /// redirects it follows, until its response body is read or dropped.
    pub(crate) gate: Gate,
    /// Where each request that reached the service notes the connection's use (SEC-009); `None`
    /// where nothing is noted.
    pub(crate) uses: Option<UseNote>,
    /// What the connection's credential may reach (SEC-027): `resources::scope_of(&record)` for a
    /// saved connection, [`ResourceScope::account`] for a listing before any project is chosen.
    pub(crate) scope: ResourceScope,
}

impl HttpClient for Joined {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        Box::pin(async move {
            if request.class() != DestinationClass::RealProject {
                return Err(Error::new(Category::InvalidInput, WRONG_CLASS));
            }
            let need = request
                .url()
                .host_str()
                .and_then(scope_need)
                .ok_or_else(|| Error::new(Category::InvalidInput, UNKNOWN_SERVICE))?;
            let scopes = scopes_for(need, self.access);
            let sent = async {
                // Read once the request has its place and before the driver takes its token.
                let uses = self.uses.as_ref();
                let used = uses.map(|uses| (uses, uses.uses.now(&self.connection)));
                let response = self
                    .driver
                    .send(
                        &*self.http,
                        &self.connection,
                        scopes,
                        self.quota.attached(),
                        &self.scope,
                        request,
                    )
                    .await?;
                // The credential went with a request that was answered: a use. Held at once and
                // written later, so that the request never waits for the store.
                if let Some((uses, credential)) = used {
                    uses.note(&self.connection, credential);
                }
                Ok(response)
            };
            self.gate.send(sent).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::scope_need;
    use firecraft_auth::ScopeNeed;
    use firecraft_clients::Request;
    use firecraft_testkit::covers;

    #[test]
    fn every_request_of_the_clients_has_a_row_of_the_scope_table() {
        covers!("CON-013", "SEC-008");
        for request in Request::ALL {
            assert!(scope_need(request.host()).is_some(), "{request:?}");
        }
        assert_eq!(
            scope_need("firebase.googleapis.com"),
            Some(ScopeNeed::FirebaseProjects)
        );
        assert_eq!(
            scope_need("firestore.googleapis.com"),
            Some(ScopeNeed::Firestore)
        );
        assert_eq!(
            scope_need("identitytoolkit.googleapis.com"),
            Some(ScopeNeed::Authentication)
        );
        assert_eq!(
            scope_need("firebasestorage.googleapis.com"),
            Some(ScopeNeed::StorageBuckets)
        );
        assert_eq!(
            scope_need("firebasedatabase.googleapis.com"),
            Some(ScopeNeed::RealtimeDatabaseInstances)
        );
        assert_eq!(
            scope_need("demo-project-default-rtdb.firebaseio.com"),
            Some(ScopeNeed::RealtimeDatabaseData)
        );
        // A host of no row gets no token.
        assert_eq!(scope_need("oauth2.googleapis.com"), None);
        assert_eq!(scope_need("example.com"), None);
    }
}
