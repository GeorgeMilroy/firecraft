//! The records of the `connections` and `credentials` families: their JSON (LOC-068), their
//! IDs, and that no `Debug` form shows a secret or an identifier (SEC-040, SEC-041).

use firecraft_model::SecretBytes;
use firecraft_ports::fakes::FakeRandom;
use firecraft_testkit::covers;

use super::{
    ConnectionRecord, Connections, CredentialRecord, Credentials, EmulatorHost, EmulatorService,
    Environment, GcloudLocationRecord, GoogleSignInRecord, Method, OAuthClientRecord,
    ProjectNumber, ProxyCredentialRecord, RecordId, Resource, ResourceKind, ResourceMark,
    ResourceSetEntry, ResourceSetKind, Secret, ServiceAccountKeyRecord, UserProject,
};
use crate::family::Family;

/// Bytes no test value contains by chance, standing for a sealed key or a token.
const SEALED: &[u8] = b"\x01sealed-key-bytes-made-in-the-test";
const REFRESH: &[u8] = b"refresh-token-made-in-the-test";
const CLIENT_SECRET: &[u8] = b"client-secret-made-in-the-test";

pub fn id(seed: u64) -> RecordId {
    RecordId::new(&FakeRandom::with_seed(seed)).unwrap()
}

pub fn connection(credential: Option<RecordId>) -> ConnectionRecord {
    ConnectionRecord {
        // The ID the keeper's tests save it under is their own: the keeper does not compare it.
        id: RecordId::parse("33333333-0000-4000-8000-000000000001").unwrap(),
        name: String::from("Demo development"),
        project_id: String::from("demo-project"),
        method: Method::ServiceAccountKey,
        environment: Environment::Development,
        read_only: false,
        principal: Some(String::from("deploy@demo-project.iam.gserviceaccount.com")),
        credential,
        user_project: UserProject::ConnectionProject,
        emulators: Vec::new(),
        principal_label: None,
        group: None,
        position: 0,
        colour: None,
        notes: String::new(),
        default_database: String::from("(default)"),
        request_concurrency: 8,
        project_number: None,
        added_resources: Vec::new(),
        resource_set: Vec::new(),
        read_only_resources: Vec::new(),
        skip_single_confirmation: false,
        automatic_counts: false,
        added: None,
        last_used: None,
    }
}

pub fn service_account_key() -> CredentialRecord {
    CredentialRecord::ServiceAccountKey(ServiceAccountKeyRecord {
        id: None,
        client_email: String::from("deploy@demo-project.iam.gserviceaccount.com"),
        project_id: String::from("demo-project"),
        key_id: Some(String::from("key-id-0")),
        sealed_key: Secret::new(SecretBytes::new(SEALED.to_vec())),
    })
}

pub fn google_sign_in(client: RecordId) -> CredentialRecord {
    CredentialRecord::GoogleSignIn(GoogleSignInRecord {
        id: RecordId::parse("33333333-0000-4000-8000-000000000011").unwrap(),
        client,
        client_id: String::from("123-abc.apps.googleusercontent.com"),
        sub: String::from("1234567890"),
        email: String::from("someone@example.com"),
        scopes: vec![String::from(
            "https://www.googleapis.com/auth/firebase.readonly",
        )],
        refresh_token: Secret::new(SecretBytes::new(REFRESH.to_vec())),
    })
}

pub fn oauth_client() -> CredentialRecord {
    CredentialRecord::OAuthClient(OAuthClientRecord {
        id: RecordId::parse("33333333-0000-4000-8000-000000000012").unwrap(),
        name: String::from("My client"),
        client_id: String::from("123-abc.apps.googleusercontent.com"),
        client_secret: Secret::new(SecretBytes::new(CLIENT_SECRET.to_vec())),
    })
}

fn manual_proxy() -> CredentialRecord {
    CredentialRecord::ManualProxy(ProxyCredentialRecord {
        id: id(5),
        host: String::from("proxy.example.com"),
        port: 3128,
        user_name: String::from("someone"),
        password: Secret::new(SecretBytes::new(b"password-made-in-the-test".to_vec())),
    })
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[test]
fn ids_are_version_4_uuids_and_nothing_else_parses() {
    covers!("LOC-045");
    let random = FakeRandom::with_seed(7);
    let first = RecordId::new(&random).unwrap();
    let second = RecordId::new(&random).unwrap();
    assert_ne!(first, second);
    for made in [&first, &second] {
        assert_eq!(made.as_str().len(), 36);
        assert_eq!(RecordId::parse(made.as_str()).as_ref(), Some(made));
        assert_eq!(made.as_str().as_bytes()[14], b'4');
    }
    for bad in [
        "",
        "0b0e7f4c-6a2e-4d1b-9c3f-1a2b3c4d5e6",
        "0b0e7f4c-6a2e-4d1b-9c3f-1a2b3c4d5e6fa",
        "0B0E7F4C-6A2E-4D1B-9C3F-1A2B3C4D5E6F",
        "0b0e7f4c-6a2e-1d1b-9c3f-1a2b3c4d5e6f",
        "0b0e7f4c-6a2e-4d1b-7c3f-1a2b3c4d5e6f",
        "0b0e7f4c06a2e-4d1b-9c3f-1a2b3c4d5e6f",
    ] {
        assert!(RecordId::parse(bad).is_none(), "{bad:?}");
    }
    assert!(RecordId::parse("0b0e7f4c-6a2e-4d1b-9c3f-1a2b3c4d5e6f").is_some());
}

#[test]
fn every_kind_of_credential_and_a_connection_go_through_their_json_and_back() {
    covers!("LOC-068");
    let client = id(3);
    for record in [
        service_account_key(),
        google_sign_in(client.clone()),
        oauth_client(),
    ] {
        let plaintext = Credentials::encode(&record).unwrap();
        assert_eq!(
            plaintext.capacity(),
            plaintext.len(),
            "one buffer of its exact size"
        );
        let back = Credentials::decode(1, &plaintext).unwrap();
        assert_eq!(
            Credentials::encode(&back).unwrap(),
            plaintext,
            "{record:?} reads back as written"
        );
        for secret in [SEALED, REFRESH, CLIENT_SECRET] {
            assert!(
                !contains(&plaintext, secret),
                "a secret is written as base64url"
            );
        }
    }
    let json: serde_json::Value =
        serde_json::from_slice(&Credentials::encode(&service_account_key()).unwrap()).unwrap();
    let key = &json["serviceAccountKey"];
    assert_eq!(
        key["clientEmail"],
        "deploy@demo-project.iam.gserviceaccount.com"
    );
    assert_eq!(key["keyId"], "key-id-0");
    let mut encoded = Vec::new();
    firecraft_auth::base64::encode_url_safe(SEALED, &mut encoded);
    assert_eq!(key["sealedKey"], String::from_utf8(encoded).unwrap());
    let CredentialRecord::ServiceAccountKey(read) =
        Credentials::decode(1, &Credentials::encode(&service_account_key()).unwrap()).unwrap()
    else {
        panic!("the kind is kept");
    };
    assert_eq!(read.signing_key().as_bytes(), SEALED);
    let key = read.key();
    assert_eq!(key.project_id(), "demo-project");
    assert_eq!(key.sealed().as_bytes(), SEALED);
    let again = ServiceAccountKeyRecord::of(&key);
    assert_eq!(again.sealed_key.expose(), SEALED);
    assert_eq!(again.key_id.as_deref(), Some("key-id-0"));

    let mut emulator = connection(None);
    emulator.method = Method::Emulator;
    emulator.environment = Environment::Local;
    emulator.user_project = UserProject::Project(String::from("demo-other"));
    emulator.emulators = vec![EmulatorHost {
        service: EmulatorService::Firestore,
        host: String::from("127.0.0.1"),
        port: 8080,
        https: false,
    }];
    for record in [connection(Some(id(4))), emulator] {
        let plaintext = Connections::encode(&record).unwrap();
        assert_eq!(Connections::decode(2, &plaintext), Some(record));
    }
}

#[test]
fn a_member_this_build_does_not_know_or_a_byte_string_not_in_base64url_is_unreadable() {
    covers!("LOC-068", "LOC-015");
    let mut json: serde_json::Value =
        serde_json::from_slice(&Connections::encode(&connection(None)).unwrap()).unwrap();
    json["colour"] = serde_json::json!("red");
    assert!(Connections::decode(2, json.to_string().as_bytes()).is_none());
    let mut json: serde_json::Value =
        serde_json::from_slice(&Credentials::encode(&service_account_key()).unwrap()).unwrap();
    json["serviceAccountKey"]["extra"] = serde_json::json!(1);
    assert!(Credentials::decode(1, json.to_string().as_bytes()).is_none());
    for bad in ["AQ==", "A Q", "+/", "x"] {
        let mut json: serde_json::Value =
            serde_json::from_slice(&Credentials::encode(&oauth_client()).unwrap()).unwrap();
        json["oAuthClient"]["clientSecret"] = serde_json::json!(bad);
        assert!(
            Credentials::decode(1, json.to_string().as_bytes()).is_none(),
            "{bad:?}"
        );
    }
    let mut json: serde_json::Value =
        serde_json::from_slice(&Connections::encode(&connection(Some(id(5)))).unwrap()).unwrap();
    json["credential"] = serde_json::json!("not-an-id");
    assert!(Connections::decode(2, json.to_string().as_bytes()).is_none());
    // Another schema version is not read as this one: version 1 has none of the members of
    // version 2, and there is no version 3 (LOC-068, LOC-070).
    let plaintext = Connections::encode(&connection(None)).unwrap();
    assert!(Connections::decode(1, &plaintext).is_none());
    assert!(Connections::decode(3, &plaintext).is_none());
    let mut json: serde_json::Value = serde_json::from_slice(&plaintext).unwrap();
    json["projectNumber"] = serde_json::json!("012");
    assert!(Connections::decode(2, json.to_string().as_bytes()).is_none());
}

#[test]
fn no_debug_form_shows_a_secret_or_an_identifier() {
    covers!("SEC-040", "SEC-041", "SEC-005");
    let client = id(6);
    let shown = format!(
        "{:?} {:?} {:?} {:?} {:#?}",
        service_account_key(),
        google_sign_in(client),
        oauth_client(),
        connection(Some(id(8))),
        Secret::new(SecretBytes::new(REFRESH.to_vec())),
    );
    for hidden in [
        "sealed-key",
        "refresh-token",
        "client-secret",
        "demo-project",
        "deploy@",
        "someone@",
        "1234567890",
        "apps.googleusercontent",
        "My client",
        "Demo development",
        "key-id-0",
    ] {
        assert!(!shown.contains(hidden), "{hidden} in {shown}");
    }
}

/// What a connection reaches, the place of `gcloud` and a proxy's credential identify the user
/// as much as an account does.
#[test]
fn no_debug_form_of_a_part_of_a_record_shows_a_host_a_path_or_a_resource() {
    covers!("SEC-040", "SEC-041");
    let host = EmulatorHost {
        service: EmulatorService::Firestore,
        host: String::from("held.internal"),
        port: 8080,
        https: true,
    };
    let resource = Resource {
        kind: ResourceKind::Bucket,
        name: String::from("held-bucket"),
    };
    let entry = ResourceSetEntry {
        kind: ResourceSetKind::Bucket,
        name: String::from("held-bucket"),
        mark: ResourceMark::Confirmed,
    };
    let location = GcloudLocationRecord {
        id: id(4),
        location: String::from("/home/held/gcloud"),
        real_path: String::from("/home/held/sdk/gcloud"),
        owner: Some(1000),
        mode: 0o755,
        size: 1,
        modified: None,
    };
    let shown = format!(
        "{host:?}\n{resource:?}\n{entry:?}\n{:?}\n{:?} {:?}\n{location:?}\n{:?}\n{:?}",
        ProjectNumber::parse("70010000").unwrap(),
        UserProject::Project(String::from("held-project")),
        UserProject::NoHeader,
        CredentialRecord::GcloudLocation(location.clone()),
        manual_proxy(),
    );
    let id = format!("{:?}", id(4));
    assert_eq!(
        shown,
        format!(
            "EmulatorHost {{ service: Firestore, host: \"<host>\", port: 8080, https: true }}\n\
             Resource {{ kind: Bucket, name: \"<identifier>\" }}\n\
             ResourceSetEntry {{ kind: Bucket, name: \"<identifier>\", mark: Confirmed }}\n\
             ProjectNumber(<identifier>)\n\
             Project(<identifier>) NoHeader\n\
             GcloudLocationRecord {{ id: {id}, .. }}\n\
             GcloudLocation(<redacted>)\n\
             ManualProxy(<redacted>)"
        )
    );
}

/// A proxy's credential is copied whole, its password in a buffer of its own, and is found by
/// its own ID; it belongs to no connection.
#[test]
fn a_manual_proxy_s_credential_is_copied_whole_and_belongs_to_no_connection() {
    covers!("LOC-070", "LOC-068");
    let proxy = manual_proxy();
    assert_eq!(proxy.id(), Some(&id(5)));
    assert!(!proxy.goes_with_its_last_connection());
    let copy = proxy.duplicate();
    assert_eq!(
        Credentials::encode(&copy).unwrap(),
        Credentials::encode(&proxy).unwrap()
    );
}

#[test]
fn only_a_service_account_key_goes_with_its_last_connection() {
    covers!("CON-054", "CON-132", "SEC-007");
    assert!(service_account_key().goes_with_its_last_connection());
    assert!(!google_sign_in(id(9)).goes_with_its_last_connection());
    assert!(!oauth_client().goes_with_its_last_connection());
}

/// SEC-009: the time of last use is additive. A record written before it was kept, without the
/// member, still reads, as never used since; a record that holds it reads it back; and a record
/// that never had one is written without the member, as before.
#[test]
fn a_connection_written_before_its_last_use_was_kept_still_reads() {
    covers!("SEC-009", "LOC-068");
    let record = connection(None);
    let plaintext = Connections::encode(&record).unwrap();
    let text = std::str::from_utf8(&plaintext).unwrap();
    assert!(!text.contains("lastUsed"), "{text}");
    let old = Connections::decode(2, &plaintext).unwrap();
    assert_eq!(old.last_used, None);

    let used = ConnectionRecord {
        last_used: Some(1_766_102_400_000),
        ..record
    };
    let plaintext = Connections::encode(&used).unwrap();
    assert!(
        std::str::from_utf8(&plaintext)
            .unwrap()
            .contains("\"lastUsed\":1766102400000")
    );
    assert_eq!(
        Connections::decode(2, &plaintext).unwrap().last_used,
        Some(1_766_102_400_000)
    );
}

/// A secret serializes only into the plaintext the store seals. Put in anything else that is
/// serialized, as a command's output, an event or an export is, its serialization fails and
/// nothing of it is written; the plaintext the store seals still holds it (SEC-001).
#[test]
fn a_secret_serializes_only_into_the_plaintext_the_store_seals() {
    covers!("SEC-001");
    #[derive(serde::Serialize)]
    struct Output {
        shown: &'static str,
        credential: CredentialRecord,
    }
    let encoded = |secret: &[u8]| {
        let mut text = Vec::new();
        firecraft_auth::base64::encode_url_safe(secret, &mut text);
        String::from_utf8(text).unwrap()
    };
    for (record, secret) in [
        (service_account_key(), SEALED),
        (google_sign_in(id(3)), REFRESH),
        (oauth_client(), CLIENT_SECRET),
    ] {
        assert!(serde_json::to_value(&record).is_err(), "{record:?}");
        assert!(serde_json::to_string(&record).is_err(), "{record:?}");
        let mut written = Vec::new();
        let output = Output {
            shown: "listing",
            credential: record.duplicate(),
        };
        assert!(serde_json::to_writer(&mut written, &output).is_err());
        assert!(
            !contains(&written, encoded(secret).as_bytes()),
            "{record:?}"
        );
        assert!(!contains(&written, secret));
        let error = serde_json::to_string(&output).unwrap_err().to_string();
        assert!(!error.contains(&encoded(secret)), "{error}");
        // The one place that seals still writes it.
        let plaintext = Credentials::encode(&record).unwrap();
        assert!(
            contains(&plaintext, encoded(secret).as_bytes()),
            "{record:?}"
        );
        // And after it, the rule holds again.
        assert!(serde_json::to_value(&record).is_err());
    }
    // The record without a secret serializes as before.
    let location = super::GcloudLocationRecord {
        id: id(4),
        location: String::from("/opt/google-cloud-sdk/bin/gcloud"),
        real_path: String::from("/opt/google-cloud-sdk/bin/gcloud"),
        owner: None,
        mode: 0o755,
        size: 1,
        modified: None,
    };
    assert!(serde_json::to_value(CredentialRecord::GcloudLocation(location)).is_ok());
}

/// Version 1 of the credentials never held a manual proxy's user name and password: such a
/// record found at version 1 is damaged, not read (LOC-070, LOC-068, LOC-015).
#[test]
fn a_manual_proxy_record_is_valid_at_version_2_only() {
    covers!("LOC-070", "LOC-068", "LOC-015");
    let proxy = manual_proxy();
    let plaintext = Credentials::encode(&proxy).unwrap();
    assert!(matches!(
        Credentials::decode(2, &plaintext),
        Some(CredentialRecord::ManualProxy(_))
    ));
    assert!(Credentials::decode(1, &plaintext).is_none());
}
