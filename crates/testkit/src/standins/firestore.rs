//! The stand-in for what the Firestore emulator cannot answer (QA-057): the database listing of
//! a real project, which the emulator does not serve (KC-526), and the refusals only a real
//! project gives, for each request of the data API the client sends (permission, a disabled API,
//! quota); and for a query, a missing index (KC-474, KC-475, since the emulator checks none,
//! KC-523), a stream that ends with an error after its documents (KC-468), and an aggregation
//! the server did not finish in its 60 seconds (KC-193).
//!
//! It serves `firestore.googleapis.com`. Each request is answered by the [`FirestoreAnswer`] a
//! test chose, success by default: success is the recorded database listing for the listing,
//! and the documented "not found" for a data request, whose successes the emulator gives.

use std::sync::{Arc, Mutex, PoisonError};

use firecraft_ports::routing::RoutingTable;

use super::server::{ReceivedRequest, Server};

/// The host this stand-in serves.
pub const HOST: &str = "firestore.googleapis.com";

/// The requests of the Firestore client, as the stand-in tells them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FirestoreRequest {
    /// `GET /v1/projects/{project}/databases` (KC-011).
    Databases,
    /// `POST …/documents:listCollectionIds` or `…/documents/{path}:listCollectionIds`.
    CollectionIds,
    /// `GET …/documents/{collection path}`.
    List,
    /// `POST …/documents:batchGet` (KC-494).
    BatchGet,
    /// `POST …/documents:commit`.
    Commit,
    /// `POST …/documents:runQuery` or `…/documents/{path}:runQuery`.
    RunQuery,
    /// `POST …/documents:runAggregationQuery` or `…/documents/{path}:runAggregationQuery`.
    RunAggregationQuery,
}

impl FirestoreRequest {
    /// Every request.
    pub const ALL: [Self; 7] = [
        Self::Databases,
        Self::CollectionIds,
        Self::List,
        Self::BatchGet,
        Self::Commit,
        Self::RunQuery,
        Self::RunAggregationQuery,
    ];

    /// The request `method` and `path` are, if any.
    fn of(method: &str, path: &str) -> Option<Self> {
        let segments: Vec<&str> = path.split('/').collect();
        match (method, segments.as_slice()) {
            ("GET", ["", "v1", "projects", _, "databases"]) => Some(Self::Databases),
            ("POST", ["", "v1", "projects", _, "databases", _, rest @ ..]) => {
                let last = rest.last().copied().unwrap_or_default();
                if last.ends_with(":listCollectionIds") {
                    Some(Self::CollectionIds)
                } else if last == "documents:batchGet" {
                    Some(Self::BatchGet)
                } else if last == "documents:commit" {
                    Some(Self::Commit)
                } else if last.ends_with(":runQuery") {
                    Some(Self::RunQuery)
                } else if last.ends_with(":runAggregationQuery") {
                    Some(Self::RunAggregationQuery)
                } else {
                    None
                }
            }
            ("GET", ["", "v1", "projects", _, "databases", _, "documents", ..]) => Some(Self::List),
            _ => None,
        }
    }

    /// The permission a refusal of the request names (KC-275).
    #[must_use]
    pub const fn permission(self) -> &'static str {
        match self {
            Self::Databases => "datastore.databases.list",
            Self::CollectionIds | Self::List | Self::RunQuery | Self::RunAggregationQuery => {
                "datastore.entities.list"
            }
            Self::BatchGet => "datastore.entities.get",
            Self::Commit => "datastore.entities.update",
        }
    }
}

/// What every request is answered with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FirestoreAnswer {
    /// The recorded listing for the database listing; "not found" for a data request.
    Success,
    /// 403 with the `IAM_PERMISSION_DENIED` reason and the request's permission (KC-275).
    PermissionDenied,
    /// 403 for the disabled Firestore API, with the `SERVICE_DISABLED` reason and the link that
    /// enables it (KC-182).
    ServiceDisabled,
    /// 429 `RESOURCE_EXHAUSTED` (KC-274).
    Quota,
    /// For a query or an aggregation, 400 `FAILED_PRECONDITION` for a missing composite index,
    /// with a message that carries the link to create it (KC-474, KC-475).
    IndexMissing,
    /// For a query, 200 with two documents and then an error message inside the stream
    /// (KC-468).
    StreamError,
    /// For an aggregation, 504 `DEADLINE_EXCEEDED`: not finished within 60 seconds (KC-193).
    DeadlineExceeded,
}

impl FirestoreAnswer {
    /// Every answer.
    pub const ALL: [Self; 7] = [
        Self::Success,
        Self::PermissionDenied,
        Self::ServiceDisabled,
        Self::Quota,
        Self::IndexMissing,
        Self::StreamError,
        Self::DeadlineExceeded,
    ];
}

/// The recorded answers, each with the register entry it was taken from.
pub mod recorded {
    use super::super::server::Answer;
    use super::{FirestoreAnswer, FirestoreRequest, HOST};

    /// The database listing of `demo-project`: a Standard database in Native mode with every
    /// attribute FireCraft reads, one in Datastore mode, and an Enterprise database whose data
    /// access is off, with members FireCraft does not read (KC-040, KC-011).
    #[must_use]
    pub fn databases() -> Answer {
        Answer::json(
            200,
            concat!(
                r#"{"databases":["#,
                r#"{"name":"projects/demo-project/databases/(default)","uid":"00000000-0000-4000-8000-000000000001","createTime":"2026-01-02T03:04:05.123456Z","locationId":"nam5","type":"FIRESTORE_NATIVE","concurrencyMode":"PESSIMISTIC","versionRetentionPeriod":"3600s","earliestVersionTime":"2026-12-19T09:00:00Z","pointInTimeRecoveryEnablement":"POINT_IN_TIME_RECOVERY_ENABLED","appEngineIntegrationMode":"DISABLED","keyPrefix":"s","deleteProtectionState":"DELETE_PROTECTION_DISABLED","databaseEdition":"STANDARD","firestoreDataAccessMode":"DATA_ACCESS_MODE_ENABLED","etag":"standin"},"#,
                r#"{"name":"projects/demo-project/databases/legacy","locationId":"europe-west1","type":"DATASTORE_MODE","databaseEdition":"STANDARD"},"#,
                r#"{"name":"projects/demo-project/databases/enterprise-db","locationId":"us-east1","type":"FIRESTORE_NATIVE","databaseEdition":"ENTERPRISE","firestoreDataAccessMode":"DATA_ACCESS_MODE_DISABLED","mongodbCompatibleDataAccessMode":"DATA_ACCESS_MODE_ENABLED","pointInTimeRecoveryEnablement":"POINT_IN_TIME_RECOVERY_DISABLED"}"#,
                r#"]}"#
            ),
            "KC-040",
        )
    }

    /// The answer of `request` for `answer`.
    #[must_use]
    pub fn answer(request: FirestoreRequest, answer: FirestoreAnswer) -> Answer {
        match answer {
            FirestoreAnswer::Success if request == FirestoreRequest::Databases => databases(),
            FirestoreAnswer::Success => not_found(),
            FirestoreAnswer::PermissionDenied => Answer::json(
                403,
                &format!(
                    r#"{{"error":{{"code":403,"message":"Missing or insufficient permissions.","status":"PERMISSION_DENIED","details":[{{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"IAM_PERMISSION_DENIED","domain":"googleapis.com","metadata":{{"resource":"projects/demo-project","permission":"{}"}}}}]}}}}"#,
                    request.permission()
                ),
                "KC-275",
            ),
            FirestoreAnswer::ServiceDisabled => Answer::json(
                403,
                &format!(
                    r#"{{"error":{{"code":403,"message":"The API is disabled.","status":"PERMISSION_DENIED","details":[{{"@type":"type.googleapis.com/google.rpc.Help","links":[{{"description":"Enable it","url":"https://console.developers.google.com/apis/api/{HOST}/overview?project=demo-project"}}]}},{{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"SERVICE_DISABLED","domain":"googleapis.com","metadata":{{"consumer":"projects/demo-project","service":"{HOST}"}}}}]}}}}"#
                ),
                "KC-182",
            ),
            FirestoreAnswer::Quota => Answer::json(
                429,
                r#"{"error":{"code":429,"message":"Quota exceeded.","status":"RESOURCE_EXHAUSTED"}}"#,
                "KC-274",
            ),
            FirestoreAnswer::IndexMissing => Answer::json(
                400,
                r#"{"error":{"code":400,"message":"The query requires an index. You can create it here: https://console.firebase.google.com/v1/r/project/demo-project/firestore/indexes?create_composite=example","status":"FAILED_PRECONDITION"}}"#,
                "KC-475",
            ),
            FirestoreAnswer::StreamError => Answer::json(
                200,
                &format!(
                    "[{},\n{},\n{}]",
                    found("users/u0"),
                    found("users/u1"),
                    r#"{"error":{"code":503,"message":"The service is currently unavailable.","status":"UNAVAILABLE"}}"#
                ),
                "KC-468",
            ),
            FirestoreAnswer::DeadlineExceeded => Answer::json(
                504,
                r#"{"error":{"code":504,"message":"Aggregation query timed out.","status":"DEADLINE_EXCEEDED"}}"#,
                "KC-193",
            ),
        }
    }

    /// A message of a query's stream holding the document `path` of `(default)`.
    fn found(path: &str) -> String {
        format!(
            r#"{{"document":{{"name":"projects/demo-project/databases/(default)/documents/{path}","fields":{{"a":{{"integerValue":"1"}}}},"createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z"}},"readTime":"2026-12-19T10:00:01Z"}}"#
        )
    }

    /// The answer to a request the stand-in does not play.
    #[must_use]
    pub fn not_found() -> Answer {
        Answer::json(
            404,
            r#"{"error":{"code":404,"message":"Not found.","status":"NOT_FOUND"}}"#,
            "KC-274",
        )
    }

    /// Every recorded answer of this stand-in, for the test that each cites the register.
    #[must_use]
    pub fn all() -> Vec<Answer> {
        let mut all = vec![databases(), not_found()];
        for request in FirestoreRequest::ALL {
            for kind in FirestoreAnswer::ALL {
                all.push(answer(request, kind));
            }
        }
        all
    }
}

/// The running stand-in.
#[derive(Debug)]
pub struct FirestoreApi {
    server: Server,
    answer: Arc<Mutex<FirestoreAnswer>>,
}

impl FirestoreApi {
    /// Starts the stand-in; every request answers success.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub fn start() -> std::io::Result<Self> {
        let answer = Arc::new(Mutex::new(FirestoreAnswer::Success));
        let chosen = Arc::clone(&answer);
        let server = Server::start(Arc::new(move |request: &ReceivedRequest, _: &[u8]| {
            if request.header("host") != Some(HOST) {
                return recorded::not_found();
            }
            let Some(kind) = FirestoreRequest::of(&request.method, request.path()) else {
                return recorded::not_found();
            };
            let answer = *chosen.lock().unwrap_or_else(PoisonError::into_inner);
            recorded::answer(kind, answer)
        }))?;
        Ok(Self { server, answer })
    }

    /// The route of the stand-in's host.
    ///
    /// # Errors
    ///
    /// None in practice: the host is on the allow list and the address on loopback.
    pub fn routing(&self) -> Result<RoutingTable, firecraft_model::Error> {
        RoutingTable::new().with_route(HOST, self.server.address())
    }

    /// What every request answers from now on.
    pub fn answer(&self, answer: FirestoreAnswer) {
        *self.answer.lock().unwrap_or_else(PoisonError::into_inner) = answer;
    }

    /// Every request received.
    #[must_use]
    pub fn received(&self) -> Vec<ReceivedRequest> {
        self.server.received()
    }
}

#[cfg(test)]
mod tests;
