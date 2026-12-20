//! The stand-in for the Google APIs that the project listing and the connection test of CON-002
//! call, and that no emulator offers: one server for five hosts, which tells them apart by the
//! `Host` header that the routed adapter keeps.
//!
//! Each [`Probe`] answers success until a test chooses another [`ProbeAnswer`]: the 401 of an
//! unauthenticated request, and the permission, disabled-API, scope, quota and user-project
//! errors in the shapes the register records (KC-274 to KC-277, KC-182, KC-273, KC-279).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use firecraft_ports::routing::RoutingTable;

use super::server::{ReceivedRequest, Server};

/// The requests this stand-in answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Probe {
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
}

impl Probe {
    /// Every probe.
    pub const ALL: [Self; 6] = [
        Self::ProjectList,
        Self::ProjectGet,
        Self::FirestoreDatabases,
        Self::AuthUsers,
        Self::LinkedBuckets,
        Self::DatabaseInstances,
    ];

    /// The host the probe is sent to.
    #[must_use]
    pub const fn host(self) -> &'static str {
        match self {
            Self::ProjectList | Self::ProjectGet => "firebase.googleapis.com",
            Self::FirestoreDatabases => "firestore.googleapis.com",
            Self::AuthUsers => "identitytoolkit.googleapis.com",
            Self::LinkedBuckets => "firebasestorage.googleapis.com",
            Self::DatabaseInstances => "firebasedatabase.googleapis.com",
        }
    }

    /// The path for `project` (the project number for [`Probe::DatabaseInstances`]).
    #[must_use]
    pub fn path(self, project: &str) -> String {
        match self {
            Self::ProjectList => String::from("/v1beta1/projects"),
            Self::ProjectGet => format!("/v1beta1/projects/{project}"),
            Self::FirestoreDatabases => format!("/v1/projects/{project}/databases"),
            Self::AuthUsers => format!("/v1/projects/{project}/accounts:batchGet"),
            Self::LinkedBuckets => format!("/v1beta/projects/{project}/buckets"),
            Self::DatabaseInstances => format!("/v1beta/projects/{project}/locations/-/instances"),
        }
    }

    /// The probe a request is, from its host and path.
    fn of(host: &str, path: &str) -> Option<Self> {
        let segments: Vec<&str> = path.split('/').collect();
        let probe = match (host, segments.as_slice()) {
            ("firebase.googleapis.com", ["", "v1beta1", "projects"]) => Self::ProjectList,
            ("firebase.googleapis.com", ["", "v1beta1", "projects", _]) => Self::ProjectGet,
            ("firestore.googleapis.com", ["", "v1", "projects", _, "databases"]) => {
                Self::FirestoreDatabases
            }
            ("identitytoolkit.googleapis.com", ["", "v1", "projects", _, "accounts:batchGet"]) => {
                Self::AuthUsers
            }
            ("firebasestorage.googleapis.com", ["", "v1beta", "projects", _, "buckets"]) => {
                Self::LinkedBuckets
            }
            (
                "firebasedatabase.googleapis.com",
                ["", "v1beta", "projects", _, "locations", "-", "instances"],
            ) => Self::DatabaseInstances,
            _ => return None,
        };
        Some(probe)
    }
}

/// What a probe answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProbeAnswer {
    /// The service is reachable.
    Success,
    /// 401 `UNAUTHENTICATED` (KC-274).
    Unauthenticated,
    /// 403 with the `IAM_PERMISSION_DENIED` reason and the missing permission (KC-275).
    PermissionDenied,
    /// 403 for a disabled API, with the `SERVICE_DISABLED` reason and the link that enables it
    /// (KC-182, KC-279).
    ServiceDisabled,
    /// 403 for a token without the scope (KC-277).
    ScopeInsufficient,
    /// 429 `RESOURCE_EXHAUSTED` (KC-274).
    Quota,
    /// The refusal of the quota project of `x-goog-user-project` (KC-273). Its status and
    /// message are not documented; this answer is a placeholder until KC-273 is settled.
    UserProjectDenied,
    /// Cloud Storage's own permission error, without `status` (KC-276).
    StorageForbidden,
}

impl ProbeAnswer {
    /// Every answer.
    pub const ALL: [Self; 8] = [
        Self::Success,
        Self::Unauthenticated,
        Self::PermissionDenied,
        Self::ServiceDisabled,
        Self::ScopeInsufficient,
        Self::Quota,
        Self::UserProjectDenied,
        Self::StorageForbidden,
    ];
}

/// The recorded answers, each with the register entry it was taken from.
pub mod recorded {
    use super::super::server::Answer;
    use super::{Probe, ProbeAnswer};

    /// The answer of `probe` for `answer`, for the project `demo-project`.
    #[must_use]
    pub fn answer(probe: Probe, answer: ProbeAnswer) -> Answer {
        match answer {
            ProbeAnswer::Success => success(probe),
            ProbeAnswer::Unauthenticated => Answer::json(
                401,
                r#"{"error":{"code":401,"message":"Request had invalid authentication credentials.","status":"UNAUTHENTICATED"}}"#,
                "KC-274",
            ),
            ProbeAnswer::PermissionDenied => Answer::json(
                403,
                &format!(
                    r#"{{"error":{{"code":403,"message":"Permission denied.","status":"PERMISSION_DENIED","details":[{{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"IAM_PERMISSION_DENIED","domain":"googleapis.com","metadata":{{"resource":"projects/demo-project","permission":"{}"}}}}]}}}}"#,
                    permission(probe)
                ),
                "KC-275",
            ),
            ProbeAnswer::ServiceDisabled => Answer::json(
                403,
                &format!(
                    r#"{{"error":{{"code":403,"message":"The API is disabled.","status":"PERMISSION_DENIED","details":[{{"@type":"type.googleapis.com/google.rpc.Help","links":[{{"description":"Enable it","url":"https://console.developers.google.com/apis/api/{service}/overview?project=demo-project"}}]}},{{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"SERVICE_DISABLED","domain":"googleapis.com","metadata":{{"consumer":"projects/demo-project","service":"{service}"}}}}]}}}}"#,
                    service = probe.host()
                ),
                "KC-182",
            ),
            ProbeAnswer::ScopeInsufficient => Answer::json(
                403,
                &format!(
                    r#"{{"error":{{"code":403,"message":"Request had insufficient authentication scopes.","status":"PERMISSION_DENIED","details":[{{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"ACCESS_TOKEN_SCOPE_INSUFFICIENT","domain":"googleapis.com","metadata":{{"service":"{}","method":"list"}}}}]}}}}"#,
                    probe.host()
                ),
                "KC-277",
            ),
            ProbeAnswer::Quota => Answer::json(
                429,
                r#"{"error":{"code":429,"message":"Quota exceeded.","status":"RESOURCE_EXHAUSTED"}}"#,
                "KC-274",
            ),
            ProbeAnswer::UserProjectDenied => Answer::json(
                403,
                &format!(
                    r#"{{"error":{{"code":403,"message":"Placeholder: not documented (KC-273).","status":"PERMISSION_DENIED","details":[{{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"USER_PROJECT_DENIED","domain":"googleapis.com","metadata":{{"consumer":"projects/demo-project","service":"{}"}}}}]}}}}"#,
                    probe.host()
                ),
                "KC-273",
            ),
            ProbeAnswer::StorageForbidden => Answer::json(
                403,
                r#"{"error":{"code":403,"message":"Permission denied. https://console.cloud.google.com/iam-admin/troubleshooter;errorId=standin","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"forbidden","domain":"global","metadata":{"permission":"storage.buckets.list","error_info_id":"standin"}}]}}"#,
                "KC-276",
            ),
        }
    }

    fn success(probe: Probe) -> Answer {
        match probe {
            Probe::ProjectList => Answer::json(
                200,
                r#"{"results":[{"projectId":"demo-project","projectNumber":"123456789012"}]}"#,
                "KC-010",
            ),
            Probe::ProjectGet => Answer::json(
                200,
                r#"{"projectId":"demo-project","projectNumber":"123456789012"}"#,
                "KC-293",
            ),
            Probe::FirestoreDatabases => Answer::json(
                200,
                r#"{"databases":[{"name":"projects/demo-project/databases/(default)"}]}"#,
                "KC-011",
            ),
            Probe::AuthUsers => Answer::json(200, "{}", "KC-050"),
            Probe::LinkedBuckets => Answer::json(
                200,
                r#"{"buckets":[{"name":"projects/demo-project/buckets/demo-project.firebasestorage.app"}]}"#,
                "KC-013",
            ),
            Probe::DatabaseInstances => Answer::json(
                200,
                r#"{"instances":[{"name":"projects/123456789012/locations/us-central1/instances/demo-project-default-rtdb"}]}"#,
                "KC-012",
            ),
        }
    }

    /// The permission a refusal of `probe` names.
    const fn permission(probe: Probe) -> &'static str {
        match probe {
            Probe::ProjectList => "firebase.projects.list",
            Probe::ProjectGet => "firebase.projects.get",
            Probe::FirestoreDatabases => "datastore.databases.list",
            Probe::AuthUsers => "firebaseauth.users.get",
            Probe::LinkedBuckets => "firebasestorage.buckets.list",
            Probe::DatabaseInstances => "firebasedatabase.instances.list",
        }
    }

    /// An answer to a request no probe describes.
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
        let mut all = vec![not_found()];
        for probe in Probe::ALL {
            for kind in ProbeAnswer::ALL {
                all.push(answer(probe, kind));
            }
        }
        all
    }
}

/// The running stand-in.
#[derive(Debug)]
pub struct GoogleApis {
    server: Server,
    answers: Arc<Mutex<BTreeMap<Probe, ProbeAnswer>>>,
}

impl GoogleApis {
    /// Starts the stand-in; every probe answers success.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub fn start() -> std::io::Result<Self> {
        let answers: Arc<Mutex<BTreeMap<Probe, ProbeAnswer>>> = Arc::default();
        let chosen = Arc::clone(&answers);
        let server = Server::start(Arc::new(move |request: &ReceivedRequest, _: &[u8]| {
            let host = request.header("host").unwrap_or_default();
            let Some(probe) = Probe::of(host, request.path()) else {
                return recorded::not_found();
            };
            if request.method != "GET" {
                return recorded::not_found();
            }
            let answer = chosen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&probe)
                .copied()
                .unwrap_or(ProbeAnswer::Success);
            recorded::answer(probe, answer)
        }))?;
        Ok(Self { server, answers })
    }

    /// Routes for every host of the stand-in.
    ///
    /// # Errors
    ///
    /// None in practice: the hosts are on the allow list and the address on loopback.
    pub fn routing(&self) -> Result<RoutingTable, firecraft_model::Error> {
        let mut table = RoutingTable::new();
        let mut hosts: Vec<&str> = Probe::ALL.iter().map(|probe| probe.host()).collect();
        hosts.dedup();
        for host in hosts {
            table = table.with_route(host, self.server.address())?;
        }
        Ok(table)
    }

    /// What `probe` answers from now on.
    pub fn answer(&self, probe: Probe, answer: ProbeAnswer) {
        self.answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(probe, answer);
    }

    /// Every request received.
    #[must_use]
    pub fn received(&self) -> Vec<ReceivedRequest> {
        self.server.received()
    }
}
