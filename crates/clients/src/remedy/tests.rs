use super::{
    Principal, ROLE_TABLE, Remedy, Role, SERVICE_USAGE_CONSUMER, ServiceName, command, remedy,
    role_for,
};
use crate::refusal::{Refusal, RefusalKind};
use crate::request::{ProjectId, Request};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

/// The knowledge register, which every line of the role table must cite.
const REGISTER: &str = include_str!("../../../../docs/research/knowledge-register.md");

fn refusal(reason: &str, metadata: &str) -> Refusal {
    let body = format!(
        r#"{{"error":{{"code":403,"status":"PERMISSION_DENIED","details":[
        {{"@type":"type.googleapis.com/google.rpc.Help","links":[{{"url":"https://console.developers.google.com/apis/api/firestore.googleapis.com/overview?project=demo-project"}}]}},
        {{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"{reason}","domain":"googleapis.com","metadata":{metadata}}}]}}}}"#
    );
    Refusal::read(Request::FirestoreDatabases, 403, body.as_bytes())
}

fn project() -> ProjectId {
    ProjectId::parse("demo-project").unwrap()
}

fn user() -> Principal {
    Principal::parse("someone@example.com").unwrap()
}

#[test]
fn each_permission_of_the_probes_has_its_role_from_the_register() {
    covers!("CON-103", "CON-002");
    for (permission, role) in [
        ("datastore.databases.list", "roles/datastore.viewer"),
        ("firebaseauth.users.get", "roles/firebaseauth.viewer"),
        (
            "firebasedatabase.instances.list",
            "roles/firebasedatabase.viewer",
        ),
        (
            "firebasestorage.buckets.list",
            "roles/firebasestorage.viewer",
        ),
        ("storage.buckets.list", "roles/storage.bucketViewer"),
        ("firebase.projects.get", "roles/firebase.viewer"),
        (
            "serviceusage.services.use",
            "roles/serviceusage.serviceUsageConsumer",
        ),
    ] {
        assert_eq!(role_for(permission).map(Role::as_str), Some(role));
    }
    for (_, role, source) in ROLE_TABLE {
        assert!(role.is_valid(), "{role:?}");
        assert!(
            REGISTER.contains(&format!("| {source} |")),
            "{source} is not an entry"
        );
        let row = REGISTER
            .lines()
            .find(|line| line.starts_with(&format!("| {source} |")))
            .unwrap();
        assert!(
            row.contains(role.as_str()),
            "{source} does not name {role:?}"
        );
    }
}

#[test]
fn an_unknown_permission_gives_no_role() {
    covers!("CON-103");
    assert_eq!(role_for("firebase.projects.list"), None);
    assert_eq!(role_for("datastore.databases.list "), None);
    let unknown = refusal(
        "IAM_PERMISSION_DENIED",
        r#"{"permission":"datastore.entities.get"}"#,
    );
    assert_eq!(unknown.kind(), RefusalKind::PermissionMissing);
    assert_eq!(remedy(&unknown), Remedy::NoKnownRole);
    assert_eq!(command(&remedy(&unknown), &project(), &user()), None);
}

#[test]
fn each_refusal_has_its_remedy_and_command() {
    covers!("CON-103", "CON-023");
    let missing = refusal(
        "IAM_PERMISSION_DENIED",
        r#"{"permission":"datastore.databases.list"}"#,
    );
    let grant = remedy(&missing);
    assert_eq!(
        grant,
        Remedy::GrantRole {
            role: Role("roles/datastore.viewer")
        }
    );
    assert!(
        command(&grant, &project(), &user())
            .unwrap()
            .contains("--role=roles/datastore.viewer")
    );

    let disabled = refusal(
        "SERVICE_DISABLED",
        r#"{"consumer":"projects/demo-project","service":"firestore.googleapis.com"}"#,
    );
    let enable = remedy(&disabled);
    let Remedy::EnableService { service, link } = &enable else {
        panic!("{enable:?}");
    };
    assert_eq!(
        service.as_ref().map(|s| s.as_received()),
        Some("firestore.googleapis.com")
    );
    assert!(link.is_some());
    assert_eq!(
        command(&enable, &project(), &user()).unwrap(),
        "gcloud services enable firestore.googleapis.com --project=demo-project"
    );

    let quota = refusal(
        "USER_PROJECT_DENIED",
        r#"{"consumer":"projects/demo-project"}"#,
    );
    assert_eq!(remedy(&quota), Remedy::GrantServiceUsageConsumer);
    assert!(
        command(&remedy(&quota), &project(), &user())
            .unwrap()
            .ends_with(&format!(
                "--role={} --condition=None",
                SERVICE_USAGE_CONSUMER.as_str()
            ))
    );

    let scope = refusal(
        "ACCESS_TOKEN_SCOPE_INSUFFICIENT",
        r#"{"permission":"datastore.databases.list"}"#,
    );
    assert_eq!(remedy(&scope), Remedy::GrantScope);
    assert_eq!(command(&remedy(&scope), &project(), &user()), None);

    let unnamed = refusal("IAM_PERMISSION_DENIED", "{}");
    assert_eq!(remedy(&unnamed), Remedy::NameTheRequest);
    assert_eq!(
        remedy(&Refusal::by_status(Request::ProjectList, 401)),
        Remedy::Nothing
    );
}

#[test]
fn a_service_name_from_an_answer_goes_into_a_command_only_when_it_passes_its_check() {
    covers!("CON-103");
    for hostile in [
        "firestore.googleapis.com; rm -rf ~",
        "firestore.googleapis.com && x",
        "$(x).googleapis.com",
        "`x`.googleapis.com",
        "firestore.googleapis.com\nx",
        "%PATH%.googleapis.com",
        "-x.googleapis.com",
        "Firestore.googleapis.com",
    ] {
        let disabled = refusal(
            "SERVICE_DISABLED",
            &format!(r#"{{"service":"{}"}}"#, hostile.replace('\n', "\\n")),
        );
        assert_eq!(
            command(&remedy(&disabled), &project(), &user()),
            None,
            "{hostile:?}"
        );
        assert!(ServiceName::parse(hostile).is_err());
    }
}

#[test]
fn a_principal_is_checked_before_it_is_put_into_a_command() {
    covers!("CON-103", "SEC-041");
    for good in [
        "someone@example.com",
        "a.b+c_d-e@sub.example.com",
        "deploy@demo-project.iam.gserviceaccount.com",
    ] {
        assert!(Principal::parse(good).is_ok(), "{good}");
    }
    for bad in [
        "",
        "someone",
        "@example.com",
        "someone@example",
        "some one@example.com",
        "someone@example.com;x",
        "\"someone\"@example.com",
        "some$one@example.com",
        "some%one@example.com",
        "someone@-x.example.com",
    ] {
        assert!(Principal::parse(bad).is_err(), "{bad:?}");
    }
    assert!(
        Principal::parse("deploy@demo-project.iam.gserviceaccount.com")
            .unwrap()
            .is_service_account()
    );
    assert!(!user().is_service_account());
    assert_eq!(format!("{:?}", user()), "Principal(<redacted>)");
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn every_command_holds_only_characters_that_stand_for_themselves(
        service in "[ -~]{0,30}",
        permission in prop::sample::select(
            ROLE_TABLE.iter().map(|(permission, _, _)| *permission).collect::<Vec<_>>()
        ),
    ) {
        covers!(P: "ARC-004", "CON-103");
        let escaped = service.replace('\\', "\\\\").replace('"', "\\\"");
        for refused in [
            refusal("SERVICE_DISABLED", &format!(r#"{{"service":"{escaped}"}}"#)),
            refusal("IAM_PERMISSION_DENIED", &format!(r#"{{"permission":"{permission}"}}"#)),
        ] {
            if let Some(text) = command(&remedy(&refused), &project(), &user()) {
                prop_assert!(
                    text.chars().all(|c| c.is_ascii_alphanumeric() || " .:-=/@_+".contains(c)),
                    "{}", text
                );
            }
        }
    }
}
