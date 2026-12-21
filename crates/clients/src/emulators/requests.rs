//! Every request this crate can send to an emulator: the emulator probe table of spec 005, and
//! nothing else (CON-128).
//!
//! Each is a `GET` of a constant path, of the emulator class (SEC-054, ARC-093), without a header
//! and without a body. No path names a project, a database, a namespace or a bucket, and no
//! request has a query, so none can create one (KC-312, KC-313, KC-319, KC-321).

use firecraft_model::{Error, StaticText, text};
use firecraft_ports::{DestinationClass, HttpRequest, Method};

use super::EmulatorService;
use super::address::EmulatorAddress;

/// What a request is sent to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// The Emulator Hub.
    Hub,
    /// The Emulator UI's server.
    Ui,
    /// An emulator of a service.
    Service(EmulatorService),
}

/// A request of the emulator probe table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EmulatorRequest {
    /// The hub's list of running emulators (KC-018, KC-308).
    HubEmulators,
    /// The hub's locator, to check a locator file (KC-310).
    HubLocator,
    /// The Emulator UI's configuration (KC-176).
    UiConfig,
    /// The Authentication emulator's root (KC-311).
    AuthRoot,
    /// The Storage emulator's `GET /v0` (KC-312).
    StorageVersion,
    /// The Storage emulator's bucket listing, in the connection test only (KC-312).
    StorageBuckets,
    /// The Firestore emulator's root (KC-177).
    FirestoreRoot,
    /// The Realtime Database emulator's root, without an `ns` (KC-177).
    DatabaseRoot,
}

impl EmulatorRequest {
    /// Every request this crate can send to an emulator.
    pub const ALL: [Self; 8] = [
        Self::HubEmulators,
        Self::HubLocator,
        Self::UiConfig,
        Self::AuthRoot,
        Self::StorageVersion,
        Self::StorageBuckets,
        Self::FirestoreRoot,
        Self::DatabaseRoot,
    ];

    /// The method: always `GET`.
    #[must_use]
    pub const fn method(self) -> Method {
        Method::Get
    }

    /// The path, a constant.
    #[must_use]
    pub const fn path(self) -> &'static str {
        match self {
            Self::HubEmulators => "/emulators",
            Self::UiConfig => "/api/config",
            Self::StorageVersion => "/v0",
            Self::StorageBuckets => "/b",
            Self::HubLocator | Self::AuthRoot | Self::FirestoreRoot | Self::DatabaseRoot => "/",
        }
    }

    /// What the request goes to.
    #[must_use]
    pub const fn target(self) -> Target {
        match self {
            Self::HubEmulators | Self::HubLocator => Target::Hub,
            Self::UiConfig => Target::Ui,
            Self::AuthRoot => Target::Service(EmulatorService::Authentication),
            Self::StorageVersion | Self::StorageBuckets => {
                Target::Service(EmulatorService::CloudStorage)
            }
            Self::FirestoreRoot => Target::Service(EmulatorService::Firestore),
            Self::DatabaseRoot => Target::Service(EmulatorService::RealtimeDatabase),
        }
    }

    /// The request's name, safe to show and to log.
    #[must_use]
    pub const fn name(self) -> StaticText {
        match self {
            Self::HubEmulators => text!("emulator.hub.emulators"),
            Self::HubLocator => text!("emulator.hub.locator"),
            Self::UiConfig => text!("emulator.ui.config"),
            Self::AuthRoot => text!("emulator.auth.root"),
            Self::StorageVersion => text!("emulator.storage.version"),
            Self::StorageBuckets => text!("emulator.storage.buckets"),
            Self::FirestoreRoot => text!("emulator.firestore.root"),
            Self::DatabaseRoot => text!("emulator.database.root"),
        }
    }

    /// The request that identifies the emulator of `service` (CON-119).
    #[must_use]
    pub const fn identifying(service: EmulatorService) -> Self {
        match service {
            EmulatorService::Firestore => Self::FirestoreRoot,
            EmulatorService::Authentication => Self::AuthRoot,
            EmulatorService::RealtimeDatabase => Self::DatabaseRoot,
            EmulatorService::CloudStorage => Self::StorageVersion,
        }
    }

    /// The request to `address`: of the emulator class, with no header and no body.
    pub(crate) fn build(self, address: &EmulatorAddress) -> Result<HttpRequest, Error> {
        HttpRequest::new(
            DestinationClass::Emulator,
            self.method(),
            address.url(self.path())?,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{EmulatorRequest, Target};
    use crate::emulators::EmulatorService;
    use crate::emulators::address::{EmulatorAddress, EmulatorHost};
    use firecraft_ports::{DestinationClass, EgressPolicy, Method};
    use firecraft_testkit::covers;

    /// The method and path pairs this crate can send, with what each goes to.
    fn sent() -> Vec<(Target, &'static str, &'static str)> {
        EmulatorRequest::ALL
            .iter()
            .map(|request| (request.target(), request.method().as_str(), request.path()))
            .collect()
    }

    #[test]
    fn the_requests_are_exactly_those_of_the_emulator_probe_table() {
        covers!("CON-128", "CON-002");
        // Copied from the emulator probe table of spec 005, section 6. A change here is a change
        // to the specification.
        let table = vec![
            (Target::Hub, "GET", "/emulators"),
            (Target::Hub, "GET", "/"),
            (Target::Ui, "GET", "/api/config"),
            (Target::Service(EmulatorService::Authentication), "GET", "/"),
            (Target::Service(EmulatorService::CloudStorage), "GET", "/v0"),
            (Target::Service(EmulatorService::CloudStorage), "GET", "/b"),
            (Target::Service(EmulatorService::Firestore), "GET", "/"),
            (
                Target::Service(EmulatorService::RealtimeDatabase),
                "GET",
                "/",
            ),
        ];
        assert_eq!(sent(), table);
        for service in EmulatorService::ALL {
            assert_eq!(
                EmulatorRequest::identifying(service).target(),
                Target::Service(service)
            );
        }
    }

    /// Whether `path` matches `pattern`, where `{…}` stands for one or more characters other
    /// than `/`.
    fn matches(pattern: &str, path: &str) -> bool {
        let mut rest = path;
        let mut parts = pattern.split('{');
        let Some(first) = parts.next() else {
            return false;
        };
        let Some(after) = rest.strip_prefix(first) else {
            return false;
        };
        rest = after;
        for part in parts {
            let Some((_, literal)) = part.split_once('}') else {
                return false;
            };
            let end = if literal.is_empty() {
                rest.len()
            } else {
                match rest.find(literal) {
                    Some(end) => end,
                    None => return false,
                }
            };
            if end == 0 || rest.get(..end).is_none_or(|segment| segment.contains('/')) {
                return false;
            }
            rest = rest
                .get(end.saturating_add(literal.len())..)
                .unwrap_or_default();
        }
        rest.is_empty()
    }

    #[test]
    fn no_request_is_among_the_forbidden_endpoints() {
        covers!("CON-128");
        // CON-128 and KC-021, KC-313, KC-314, KC-317, KC-319: per target, the method and path
        // patterns FireCraft never calls.
        let hub = [
            ("POST", "/_admin/export"),
            ("PUT", "/functions/disableBackgroundTriggers"),
            ("PUT", "/functions/enableBackgroundTriggers"),
            ("POST", "/dataconnect/clearData"),
        ];
        let firestore = [
            (
                "DELETE",
                "/emulator/v1/projects/{p}/databases/(default)/documents",
            ),
            ("POST", "/emulator/v1/projects/{p}:export"),
            ("PUT", "/emulator/v1/projects/{p}:securityRules"),
        ];
        let auth = [
            ("DELETE", "/emulator/v1/projects/{p}/accounts"),
            ("DELETE", "/emulator/v1/projects/{p}/tenants/{t}/accounts"),
            ("PATCH", "/emulator/v1/projects/{p}/config"),
            ("GET", "/emulator/v1/projects/{p}/config"),
            ("GET", "/emulator/v1/projects/{p}/oobCodes"),
            ("GET", "/emulator/v1/projects/{p}/verificationCodes"),
        ];
        let storage = [
            ("POST", "/internal/reset"),
            ("POST", "/internal/export"),
            ("PUT", "/internal/setRules"),
        ];
        for (target, method, path) in sent() {
            let forbidden: &[(&str, &str)] = match target {
                Target::Hub | Target::Ui => &hub,
                Target::Service(EmulatorService::Firestore) => &firestore,
                Target::Service(EmulatorService::Authentication) => &auth,
                Target::Service(EmulatorService::CloudStorage) => &storage,
                Target::Service(EmulatorService::RealtimeDatabase) => &[],
            };
            for (bad_method, pattern) in forbidden {
                assert!(
                    !(method == *bad_method && matches(pattern, path)),
                    "{method} {path} is {bad_method} {pattern}"
                );
            }
            // A path that names a bucket creates it (KC-313).
            assert!(
                !matches("/b/{bucket}", path) && !path.starts_with("/b/"),
                "{path}"
            );
            // The Realtime Database: no write, no rules, no export, no namespace (KC-319).
            if target == Target::Service(EmulatorService::RealtimeDatabase) {
                assert_eq!(method, "GET");
                assert!(
                    !path.contains(".settings") && !path.contains(".json"),
                    "{path}"
                );
            }
            assert!(!path.contains('?'), "{path} has a query");
            assert_eq!(method, "GET");
        }
        // The matcher itself finds what it must.
        assert!(matches(
            "/emulator/v1/projects/{p}/config",
            "/emulator/v1/projects/demo-x/config"
        ));
        assert!(matches(
            "/emulator/v1/projects/{p}:export",
            "/emulator/v1/projects/demo-x:export"
        ));
        assert!(!matches(
            "/emulator/v1/projects/{p}/config",
            "/emulator/v1/projects//config"
        ));
        assert!(!matches("/internal/reset", "/"));
    }

    #[test]
    fn every_request_is_a_bare_get_of_the_emulator_class_to_loopback() {
        covers!("SEC-054", "ARC-093", "CON-032");
        let address = EmulatorAddress::http(EmulatorHost::LOOPBACK_V4, 4400);
        for request in EmulatorRequest::ALL {
            let built = request.build(&address).unwrap();
            assert_eq!(built.class(), DestinationClass::Emulator);
            assert_eq!(built.method(), Method::Get);
            assert!(built.headers().is_empty(), "{request:?}");
            assert!(built.body().is_empty(), "{request:?}");
            assert_eq!(built.url().path(), request.path());
            assert_eq!(built.url().query(), None);
            let destination = EgressPolicy::fixed().check(built.url()).unwrap();
            assert_eq!(destination.class(), DestinationClass::Emulator);
        }
    }

    #[test]
    fn no_firestore_request_to_an_emulator_is_among_the_forbidden_endpoints() {
        covers!("SEC-060", "CON-128");
        // CON-128 and the forbidden list above: what the Firestore emulator must never be sent.
        let forbidden = [
            (
                "DELETE",
                "/emulator/v1/projects/{p}/databases/(default)/documents",
            ),
            ("POST", "/emulator/v1/projects/{p}:export"),
            ("PUT", "/emulator/v1/projects/{p}:securityRules"),
            ("POST", "/shutdown"),
        ];
        let forms = crate::firestore::EMULATOR_REQUESTS;
        assert!(!forms.is_empty());
        for (method, form) in forms {
            // Each form with a project, a database and a path of every depth put in.
            for path in ["c", "c/d", "c/d/e", "c/d/e/f"] {
                let sent = form
                    .replace("{p}", "demo-x")
                    .replace("{d}", "(default)")
                    .replace("{path}", path);
                for (bad_method, pattern) in forbidden {
                    assert!(
                        !(method.as_str() == bad_method && matches(pattern, &sent)),
                        "{method:?} {sent} is {bad_method} {pattern}"
                    );
                }
                assert!(!sent.starts_with("/emulator/"), "{sent}");
                assert!(!sent.contains('?'), "{sent}");
            }
            // The data API reads and commits; it never deletes, replaces or patches a resource.
            assert!(
                matches!(method, Method::Get | Method::Post),
                "{method:?} {form}"
            );
        }
    }
}
