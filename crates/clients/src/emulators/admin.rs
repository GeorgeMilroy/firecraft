//! What a request to an emulator may carry (CON-032): the emulators' admin token and nothing
//! else, never a real credential, which the Authentication emulator would write to its log
//! (KC-316).
//!
//! [`attach_admin`] gives a request of the emulator class the header its emulator accepts;
//! [`check_emulator_request`] is the check the engine's transport runs on every request of the
//! emulator class before it is sent. Both agree with `firecraft_auth::attach`, which attaches
//! the same `Bearer owner` to an emulator connection's requests and refuses a real token for
//! them; `clients` cannot use that crate (spec 002, layer table), so the value is repeated here
//! and a test of each crate holds it to the register.

use firecraft_model::{Category, Error, ErrorCode, error_code};
use firecraft_ports::{DestinationClass, HttpRequest};

use super::EmulatorService;
use super::requests::Target;

/// The admin token every emulator of a service accepts: the database emulators (KC-020), the
/// Authentication emulator, in any letter case (KC-315), and the Storage emulator, beside
/// `Firebase owner` (KC-020a).
pub const ADMIN_AUTHORIZATION: &str = "Bearer owner";

/// The header of a user credential's quota project, which a request to an emulator never
/// carries (CON-023 is for real projects only).
pub const USER_PROJECT_HEADER: &str = "x-goog-user-project";

/// A request of another class was given the admin token.
pub const NOT_AN_EMULATOR_REQUEST: ErrorCode = error_code!("clients.admin_token_wrong_class");
/// A request to an emulator carries a credential other than the admin token.
pub const REAL_CREDENTIAL: ErrorCode = error_code!("clients.emulator_real_credential");
/// A request to an emulator carries a quota project.
pub const USER_PROJECT: ErrorCode = error_code!("clients.emulator_user_project");

/// The `Authorization` value the emulator of `target` accepts as an administrator; `None` for
/// the hub and the Emulator UI, which take none.
#[must_use]
pub const fn admin_authorization(target: Target) -> Option<&'static str> {
    match target {
        Target::Hub | Target::Ui => None,
        Target::Service(
            EmulatorService::Firestore
            | EmulatorService::RealtimeDatabase
            | EmulatorService::Authentication
            | EmulatorService::CloudStorage,
        ) => Some(ADMIN_AUTHORIZATION),
    }
}

/// `request` with the admin token of `target`'s emulator, when it takes one.
///
/// # Errors
///
/// [`NOT_AN_EMULATOR_REQUEST`] for a request of another class than emulator: the admin token
/// never goes to a real project or the release check. The request's own error
/// (`http.header_repeated`) when it already carries an `Authorization`, so that nothing else is
/// sent beside or instead of the admin token.
pub fn attach_admin(request: HttpRequest, target: Target) -> Result<HttpRequest, Error> {
    if request.class() != DestinationClass::Emulator {
        return Err(Error::new(Category::InvalidInput, NOT_AN_EMULATOR_REQUEST));
    }
    match admin_authorization(target) {
        Some(value) => request.with_header("authorization", value),
        None => Ok(request),
    }
}

/// Checks a request before it is sent: a request of the emulator class carries no
/// `Authorization` other than [`ADMIN_AUTHORIZATION`], no other credential header, and no
/// `x-goog-user-project` (CON-032). A request of another class is not this check's to judge.
///
/// # Errors
///
/// `InvalidInput` with [`REAL_CREDENTIAL`] or [`USER_PROJECT`]; neither the header's value nor
/// the URL is in the error.
pub fn check_emulator_request(request: &HttpRequest) -> Result<(), Error> {
    if request.class() != DestinationClass::Emulator {
        return Ok(());
    }
    for header in request.headers() {
        if header.name() == USER_PROJECT_HEADER {
            return Err(Error::new(Category::InvalidInput, USER_PROJECT));
        }
        let admin =
            header.name() == "authorization" && header.value() == ADMIN_AUTHORIZATION.as_bytes();
        if header.is_credential() && !admin {
            return Err(Error::new(Category::InvalidInput, REAL_CREDENTIAL));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        ADMIN_AUTHORIZATION, NOT_AN_EMULATOR_REQUEST, REAL_CREDENTIAL, USER_PROJECT,
        admin_authorization, attach_admin, check_emulator_request,
    };
    use crate::emulators::EmulatorService;
    use crate::emulators::requests::{EmulatorRequest, Target};
    use firecraft_model::SecretBytes;
    use firecraft_ports::{DestinationClass, HttpRequest, Method, Url};
    use firecraft_testkit::covers;

    fn request(class: DestinationClass, url: &str) -> HttpRequest {
        HttpRequest::new(class, Method::Get, Url::parse(url).unwrap()).unwrap()
    }

    fn emulator() -> HttpRequest {
        request(DestinationClass::Emulator, "http://127.0.0.1:8080/")
    }

    #[test]
    fn the_admin_token_is_the_one_the_register_records() {
        covers!("CON-032");
        // KC-020, KC-315 and KC-020a all accept exactly this value.
        assert_eq!(ADMIN_AUTHORIZATION, "Bearer owner");
        for service in EmulatorService::ALL {
            assert_eq!(
                admin_authorization(Target::Service(service)),
                Some("Bearer owner")
            );
        }
        assert_eq!(admin_authorization(Target::Hub), None);
        assert_eq!(admin_authorization(Target::Ui), None);
    }

    #[test]
    fn the_admin_token_goes_only_to_an_emulator_and_alone() {
        covers!("CON-032", "CON-033", "SEC-054");
        for service in EmulatorService::ALL {
            let sent = attach_admin(emulator(), Target::Service(service)).unwrap();
            let headers: Vec<(&str, &[u8])> = sent
                .headers()
                .iter()
                .map(|header| (header.name(), header.value()))
                .collect();
            assert_eq!(headers, [("authorization", &b"Bearer owner"[..])]);
            check_emulator_request(&sent).unwrap();
        }
        let hub = attach_admin(emulator(), Target::Hub).unwrap();
        assert!(hub.headers().is_empty());
        for class in [DestinationClass::RealProject, DestinationClass::Application] {
            let error = attach_admin(
                request(class, "https://firestore.googleapis.com/"),
                Target::Service(EmulatorService::Firestore),
            )
            .unwrap_err();
            assert_eq!(error.code(), NOT_AN_EMULATOR_REQUEST);
        }
        // A request that already carries a credential is never given a second one.
        let carried = emulator()
            .with_header("authorization", "Bearer ya29.made-up")
            .unwrap();
        assert!(attach_admin(carried, Target::Service(EmulatorService::Authentication)).is_err());
    }

    #[test]
    fn a_request_to_an_emulator_with_a_real_credential_or_a_quota_project_is_refused() {
        covers!("CON-032", "SEC-040");
        let token = "Bearer ya29.made-up-token-value";
        for (name, value) in [
            ("authorization", token),
            ("authorization", "Bearer OWNER"),
            ("authorization", "Firebase owner"),
            ("x-goog-api-key", "made-up-key"),
            ("x-firebase-appcheck", "made-up"),
            ("x-goog-iam-authorization-token", "made-up"),
        ] {
            let sent = emulator()
                .with_secret_header(name, SecretBytes::new(value.as_bytes().to_vec()))
                .unwrap();
            let error = check_emulator_request(&sent).unwrap_err();
            assert_eq!(error.code(), REAL_CREDENTIAL, "{name}");
            assert!(!format!("{error:?}").contains("ya29"), "{error:?}");
        }
        let quota = emulator()
            .with_header("x-goog-user-project", "demo-project")
            .unwrap();
        assert_eq!(
            check_emulator_request(&quota).unwrap_err().code(),
            USER_PROJECT
        );
        let quota = attach_admin(
            request(DestinationClass::Emulator, "http://127.0.0.1:9099/")
                .with_header("X-Goog-User-Project", "demo-project")
                .unwrap(),
            Target::Service(EmulatorService::Authentication),
        )
        .unwrap();
        assert_eq!(
            check_emulator_request(&quota).unwrap_err().code(),
            USER_PROJECT
        );
        // Every request of the probe table passes as built, and with the admin token.
        let address =
            crate::emulators::address::EmulatorAddress::default_for(EmulatorService::Firestore);
        for each in EmulatorRequest::ALL {
            let built = each.build(&address).unwrap();
            check_emulator_request(&built).unwrap();
            check_emulator_request(&attach_admin(built, each.target()).unwrap()).unwrap();
        }
        // A real project's request is not this check's.
        let real = request(
            DestinationClass::RealProject,
            "https://firestore.googleapis.com/",
        )
        .with_header("authorization", token)
        .unwrap();
        check_emulator_request(&real).unwrap();
    }
}
