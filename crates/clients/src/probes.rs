//! The probes of the connection test (CON-002 and its table): one small request per service,
//! whose answer is used only to say whether the service can be reached. Nothing of a successful
//! answer is returned or kept; it is checked to be a JSON object, the shape every probe's API
//! documents, and dropped.
//!
//! The result is per service: reachable; refused, with the [`Refusal`] Google answered, from which
//! [`crate::remedy`] gives the next step; or failed, for the network, a timeout, an answer above
//! its limit or one that is not what the API documents. One service's result never changes
//! another's, and the four probes run at the same time ([`test_connection`]).
//!
//! For a token FireCraft did not ask scopes for, a pasted or a `gcloud` token, the Realtime
//! Database result says that the instance listing works and that reading data with this token is
//! not known until KC-095 is settled, never that it is denied (CON-029).

use std::fmt;

use firecraft_model::Error;
use firecraft_ports::HttpClient;

use crate::exchange::{ClientError, fetch};
use crate::join::join_all;
use crate::projects::project_number;
use crate::refusal::{Refusal, RefusalKind};
use crate::request::{MAX_RESULTS_PARAMETER, ProjectId, Request, get, number_path, project_path};

/// The kind of credential the connection uses, as a plain value: this crate does not know
/// `auth`, and the caller does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CredentialKind {
    /// A service account key: FireCraft asks for each service's scope (CON-013).
    ServiceAccount,
    /// A Google sign-in: FireCraft asks for the scopes the user chose (CON-105).
    GoogleSignIn,
    /// A `gcloud` token: its scopes are those of the user's sign-in (KC-285).
    Gcloud,
    /// A pasted token: its scopes are whatever the user's sign-in granted (CON-029).
    PastedToken,
}

impl CredentialKind {
    /// Whether reading Realtime Database data with this credential's token is not known (KC-095,
    /// CON-029): FireCraft did not choose its scopes.
    #[must_use]
    pub const fn realtime_data_unknown(self) -> bool {
        matches!(self, Self::Gcloud | Self::PastedToken)
    }
}

/// A service of the connection test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Service {
    /// Cloud Firestore: list databases (KC-011).
    Firestore,
    /// Authentication: list users with a page size of one (KC-050).
    Authentication,
    /// Cloud Storage: the buckets linked to Firebase, one page (KC-013).
    CloudStorage,
    /// Realtime Database: the project number (KC-293), then the instances, one page (KC-012).
    RealtimeDatabase,
}

impl Service {
    /// Every service, in the order of CON-002's table.
    pub const ALL: [Self; 4] = [
        Self::Firestore,
        Self::Authentication,
        Self::CloudStorage,
        Self::RealtimeDatabase,
    ];
}

/// One service's result.
#[derive(Clone, PartialEq, Eq)]
pub enum ServiceResult {
    /// The probe was answered with success.
    Reachable,
    /// The Realtime Database instance listing works; whether this token can read data is not
    /// known until KC-095 is settled (CON-029).
    ListingWorksDataUnknown,
    /// Google refused the probe, or for the Realtime Database the `projects.get` before it.
    Refused(Refusal),
    /// No usable answer.
    Failed(Error),
}

impl fmt::Debug for ServiceResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reachable => f.write_str("Reachable"),
            Self::ListingWorksDataUnknown => f.write_str("ListingWorksDataUnknown"),
            Self::Refused(refusal) => f.debug_tuple("Refused").field(refusal).finish(),
            Self::Failed(error) => f.debug_tuple("Failed").field(error).finish(),
        }
    }
}

impl From<ClientError> for ServiceResult {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::Refused(refusal) => Self::Refused(*refusal),
            ClientError::Failed(error) => Self::Failed(error),
        }
    }
}

/// The results of the connection test, one per service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionTest {
    results: Vec<(Service, ServiceResult)>,
}

impl ConnectionTest {
    /// The result of `service`.
    #[must_use]
    pub fn result(&self, service: Service) -> Option<&ServiceResult> {
        self.results
            .iter()
            .find(|(known, _)| *known == service)
            .map(|(_, result)| result)
    }

    /// Every result, in the order of [`Service::ALL`].
    #[must_use]
    pub fn results(&self) -> &[(Service, ServiceResult)] {
        &self.results
    }

    /// Whether Google does not know the project (CON-102): its own outcome, apart from a missing
    /// permission. See [`unsettled::project_unknown`].
    #[must_use]
    pub fn project_unknown(&self) -> bool {
        unsettled::project_unknown(self)
    }
}

/// Sends the probe of `service` for `project`.
pub async fn probe(
    http: &dyn HttpClient,
    service: Service,
    project: &ProjectId,
    credential: CredentialKind,
) -> ServiceResult {
    let outcome = match service {
        Service::Firestore => list(http, Request::FirestoreDatabases, project, &[]).await,
        Service::Authentication => {
            list(
                http,
                Request::AuthUsers,
                project,
                &[(MAX_RESULTS_PARAMETER, "1")],
            )
            .await
        }
        Service::CloudStorage => list(http, Request::LinkedBuckets, project, &[]).await,
        Service::RealtimeDatabase => instances(http, project).await,
    };
    match outcome {
        Ok(()) if service == Service::RealtimeDatabase && credential.realtime_data_unknown() => {
            ServiceResult::ListingWorksDataUnknown
        }
        Ok(()) => ServiceResult::Reachable,
        Err(error) => error.into(),
    }
}

/// Sends the four probes at the same time and gathers their results.
pub async fn test_connection(
    http: &dyn HttpClient,
    project: &ProjectId,
    credential: CredentialKind,
) -> ConnectionTest {
    let futures = Service::ALL
        .iter()
        .map(|service| {
            let service = *service;
            let future: firecraft_ports::BoxFuture<'_, (Service, ServiceResult)> =
                Box::pin(async move { (service, probe(http, service, project, credential).await) });
            future
        })
        .collect();
    ConnectionTest {
        results: join_all(futures).await,
    }
}

async fn list(
    http: &dyn HttpClient,
    request: Request,
    project: &ProjectId,
    query: &[(&str, &str)],
) -> Result<(), ClientError> {
    let built =
        get(request, &project_path(request, project), query).map_err(ClientError::Failed)?;
    // The answer says only that the service was reached: it is dropped unread.
    fetch(http, request, built).await.map(drop)
}

async fn instances(http: &dyn HttpClient, project: &ProjectId) -> Result<(), ClientError> {
    let number = project_number(http, project).await?;
    let built =
        get(Request::DatabaseInstances, &number_path(&number), &[]).map_err(ClientError::Failed)?;
    fetch(http, Request::DatabaseInstances, built)
        .await
        .map(drop)
}

/// The one decision of this module that rests on an entry the register leaves open.
pub mod unsettled {
    use super::{ConnectionTest, ServiceResult};
    use crate::refusal::RefusalKind;

    /// Whether the test says that Google does not know the project: every service, the
    /// `projects.get` before the Realtime Database listing included, answered "not found".
    ///
    /// It assumes that an API answers a project it does not know with `NOT_FOUND` (or 404), not
    /// with a permission refusal, which KC-278 leaves open. Where an API answers 403 instead, the
    /// test reports the refusal and the user still sees the request named (CON-103). One service
    /// alone answering "not found" is not enough: a Google Cloud project that is not a Firebase
    /// project may be unknown to Firebase Management and known to the others (CON-102).
    #[must_use]
    pub fn project_unknown(test: &ConnectionTest) -> bool {
        !test.results.is_empty()
            && test.results.iter().all(|(_, result)| {
                matches!(result, ServiceResult::Refused(refusal)
                    if refusal.kind() == RefusalKind::NotFound)
            })
    }
}

/// Whether `result` is a refusal of `kind`.
#[must_use]
pub fn is_refused_as(result: &ServiceResult, kind: RefusalKind) -> bool {
    matches!(result, ServiceResult::Refused(refusal) if refusal.kind() == kind)
}

#[cfg(test)]
mod tests;
