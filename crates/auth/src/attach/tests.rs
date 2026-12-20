//! What a request carries, for each credential and destination class (SEC-024, SEC-054,
//! CON-023, CON-024, CON-032, CON-033).

use firecraft_model::SecretBytes;
use firecraft_ports::{DestinationClass, HttpRequest, Method, Url};
use firecraft_testkit::covers;

use super::{
    Attachment, Credential, EMULATOR_ADMIN_AUTHORIZATION, QuotaProject, USER_PROJECT_HEADER,
    USER_PROJECT_REQUIRED, WRONG_CLASS, attach, attachment,
};
use crate::token::AccessToken;
use crate::token_info::{Account, CredentialKind};

const CLASSES: [DestinationClass; 3] = [
    DestinationClass::RealProject,
    DestinationClass::Emulator,
    DestinationClass::Application,
];

const KINDS: [CredentialKind; 4] = [
    CredentialKind::ServiceAccountKey,
    CredentialKind::Gcloud,
    CredentialKind::PastedToken,
    CredentialKind::GoogleSignIn,
];

fn token(kind: CredentialKind, account: &Account) -> Credential<'_> {
    Credential::Token { kind, account }
}

#[test]
fn a_token_goes_only_with_a_real_project_request_and_an_emulator_gets_only_its_admin_token() {
    covers!("SEC-024", "SEC-054", "CON-032", "CON-033");
    let unknown = Account::Unknown;
    for class in CLASSES {
        for kind in KINDS {
            let result = attachment(token(kind, &unknown), QuotaProject::Project("p"), class);
            match class {
                DestinationClass::RealProject => {
                    assert!(matches!(result, Ok(Attachment::Token { .. })), "{kind:?}");
                }
                _ => assert_eq!(
                    result.unwrap_err().code(),
                    WRONG_CLASS,
                    "{kind:?} {class:?}"
                ),
            }
        }
        let emulator = attachment(Credential::Emulator, QuotaProject::NotChosen, class);
        match class {
            DestinationClass::Emulator => assert_eq!(emulator.unwrap(), Attachment::EmulatorAdmin),
            _ => assert_eq!(emulator.unwrap_err().code(), WRONG_CLASS, "{class:?}"),
        }
    }
}

#[test]
fn user_credentials_name_the_quota_project_and_a_listing_before_a_project_names_none() {
    covers!("CON-023", "CON-024", "CON-029");
    let real = DestinationClass::RealProject;
    let project = QuotaProject::Project("demo-project");
    let header =
        |kind, account: &Account, quota| match attachment(token(kind, account), quota, real) {
            Ok(Attachment::Token { user_project }) => user_project,
            other => panic!("{other:?}"),
        };
    let unknown = Account::Unknown;
    let user = Account::Known(String::from("someone@example.com"));
    let robot = Account::Known(String::from("deploy@demo-project.iam.gserviceaccount.com"));
    // A service account key never sends it.
    assert_eq!(
        header(CredentialKind::ServiceAccountKey, &unknown, project),
        None
    );
    // `gcloud`: by the account the token-information answer named; sent while it is unknown.
    assert_eq!(
        header(CredentialKind::Gcloud, &unknown, project).as_deref(),
        Some("demo-project")
    );
    assert_eq!(
        header(CredentialKind::Gcloud, &user, project).as_deref(),
        Some("demo-project")
    );
    assert_eq!(header(CredentialKind::Gcloud, &robot, project), None);
    // A pasted token and a Google sign-in are user credentials.
    for kind in [CredentialKind::PastedToken, CredentialKind::GoogleSignIn] {
        assert_eq!(
            header(kind, &unknown, QuotaProject::Project("demo-other")).as_deref(),
            Some("demo-other")
        );
        // Before any project is chosen, no header (CON-024).
        assert_eq!(header(kind, &unknown, QuotaProject::NotChosen), None);
    }
    // Only a Google sign-in may choose to send none.
    assert_eq!(
        header(
            CredentialKind::GoogleSignIn,
            &unknown,
            QuotaProject::NoneChosen
        ),
        None
    );
    for kind in [CredentialKind::Gcloud, CredentialKind::PastedToken] {
        let error = attachment(token(kind, &unknown), QuotaProject::NoneChosen, real).unwrap_err();
        assert_eq!(error.code(), USER_PROJECT_REQUIRED);
    }
    assert!(!format!("{project:?}").contains("demo"));
}

#[test]
fn the_token_is_a_secret_header_and_the_emulator_token_is_the_documented_one() {
    covers!("SEC-024", "SEC-005", "CON-032");
    let request = |class, url: &str| HttpRequest::new(class, Method::Get, Url::parse(url).unwrap());
    let held = AccessToken::from_secret(SecretBytes::new(b"tok-1".to_vec())).unwrap();
    let real = attach(
        request(
            DestinationClass::RealProject,
            "https://firestore.googleapis.com/v1/projects/demo-project/databases",
        )
        .unwrap(),
        &Attachment::Token {
            user_project: Some(String::from("demo-project")),
        },
        Some(&held),
    )
    .unwrap();
    let names: Vec<&str> = real.headers().iter().map(|header| header.name()).collect();
    assert_eq!(names, ["authorization", USER_PROJECT_HEADER]);
    assert_eq!(real.headers()[0].value(), b"Bearer tok-1");
    assert!(real.url().query().is_none(), "never in the URL");
    let emulator = attach(
        request(DestinationClass::Emulator, "http://127.0.0.1:8080/").unwrap(),
        &Attachment::EmulatorAdmin,
        Some(&held),
    )
    .unwrap();
    assert_eq!(
        emulator.headers()[0].value(),
        EMULATOR_ADMIN_AUTHORIZATION.as_bytes()
    );
    assert_eq!(emulator.headers().len(), 1);
    // A token to attach and none given is an error, not a request without one.
    assert!(
        attach(
            request(
                DestinationClass::RealProject,
                "https://firestore.googleapis.com/"
            )
            .unwrap(),
            &Attachment::Token { user_project: None },
            None,
        )
        .is_err()
    );
}
