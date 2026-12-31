//! Tests of a connection as the settings file holds it, without a store.

use firecraft_model::FactValue;
use firecraft_store::records::{
    ConnectionRecord, EmulatorHost, EmulatorService as StoredService, Environment, Method,
    ProjectNumber, RecordId, UserProject,
};
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::{
    Confirmed, FileConnection, FileResource, FileResourceKind, FileResourceMark,
    FileResourceSetEntry, FileResourceSetKind, MAX_FILE_CONNECTIONS, Member, confirmation_key,
    differences, keeps_credential, read_section,
};
use crate::settings::FILE_INVALID_SECTION;

const ID: &str = "6f1c2a40-1b2c-4d3e-8f40-5a6b7c8d9e01";
const CREDENTIAL: &str = "7a2b3c4d-5e6f-4a1b-9c2d-3e4f5a6b7c8d";

/// A saved connection of `method`, with a credential, the dates this device keeps, and every
/// setting away from its default.
fn saved(method: Method) -> ConnectionRecord {
    let emulator = method == Method::Emulator;
    let mut record = ConnectionRecord::new(
        RecordId::parse(ID).unwrap(),
        String::from("Demo"),
        String::from("demo-project"),
        method,
        if emulator {
            Environment::Local
        } else {
            Environment::Staging
        },
        (!emulator && method != Method::PastedToken).then(|| String::from("someone@example.com")),
        (!emulator).then(|| RecordId::parse(CREDENTIAL).unwrap()),
    );
    record.read_only = true;
    record.group = Some(String::from("Team"));
    record.position = 7;
    record.colour = Some(3);
    record.notes = String::from("Kept for the demo");
    record.request_concurrency = 4;
    record.added = Some(1_766_102_400_000);
    record.last_used = Some(1_766_102_500_000);
    if method == Method::PastedToken {
        record.principal_label = Some(String::from("my token"));
    }
    if emulator {
        record.emulators = vec![EmulatorHost {
            service: StoredService::Firestore,
            host: String::from("127.0.0.1"),
            port: 8080,
            https: false,
        }];
    }
    record
}

/// A file's project number is checked for its form and never taken: the connection read from the
/// file holds none, so the scope of its credential admits no request that names a project by the
/// file's number, and the number is never a difference to confirm (CON-040, SEC-027, LOC-071).
#[test]
fn the_project_number_of_a_file_is_never_taken() {
    covers!("SEC-027", "LOC-071");
    let saved = saved(Method::ServiceAccountKey);
    let mut form = serde_json::to_value(FileConnection::of(&saved)).unwrap();
    form["projectNumber"] = json!("999999999999");
    let file: FileConnection = serde_json::from_value(form).unwrap();
    let incoming = file.record(1).unwrap();
    assert!(keeps_credential(&saved, &incoming), "the credential stays");
    assert_eq!(incoming.project_number, None);

    let mut numbered = saved.clone();
    numbered.project_number = ProjectNumber::parse("123456789012");
    for held in [&saved, &numbered] {
        assert!(
            differences(held, &incoming)
                .iter()
                .all(|difference| difference.member != Member::ProjectNumber)
        );
    }

    let scope = crate::connections::resources::scope_of(&incoming);
    let by_number = firecraft_ports::Url::parse(
        "https://firestore.googleapis.com/v1/projects/999999999999/databases",
    )
    .unwrap();
    assert!(scope.check(&by_number).is_err());
    let by_id = firecraft_ports::Url::parse(
        "https://firestore.googleapis.com/v1/projects/demo-project/databases",
    )
    .unwrap();
    assert!(scope.check(&by_id).is_ok());

    // A number that is not one is still refused where it stands.
    form = serde_json::to_value(FileConnection::of(&saved)).unwrap();
    form["projectNumber"] = json!("12x");
    let file: FileConnection = serde_json::from_value(form).unwrap();
    assert_eq!(file.record(1).unwrap_err().code(), FILE_INVALID_SECTION);
}

const METHODS: [Method; 5] = [
    Method::ServiceAccountKey,
    Method::Gcloud,
    Method::PastedToken,
    Method::Emulator,
    Method::GoogleSignIn,
];

fn text_fact(error: &firecraft_model::Error, name: &str) -> Option<&'static str> {
    error.fact(name).and_then(|value| value.as_text())
}

/// A connection of every method is written with what the user chose and nothing a device keeps
/// for itself: no credential ID, no date, no place in the order; and it reads back as the same
/// connection, with no credential (LOC-045, SEC-065, CON-027, CON-125).
#[test]
fn a_connection_is_written_without_its_credential_and_reads_back_the_same() {
    covers!("LOC-045", "SEC-065", "CON-027", "CON-125");
    for method in METHODS {
        let record = saved(method);
        let file = FileConnection::of(&record);
        let text = serde_json::to_string(&file).unwrap();
        assert!(!text.contains(CREDENTIAL), "{method:?}: {text}");
        for member in [
            "credential",
            "added",
            "lastUsed",
            "position",
            "location",
            "key",
        ] {
            assert!(
                !text.contains(&format!("\"{member}\"")),
                "{method:?}: {member}"
            );
        }
        let read = read_section(&json!([serde_json::to_value(&file).unwrap()]), 2).unwrap();
        assert_eq!(read, std::slice::from_ref(&file));
        let back = read[0].record(1).unwrap();
        assert_eq!(back.credential, None, "{method:?}");
        assert_eq!(back.added, None);
        assert_eq!(back.last_used, None);
        assert_eq!(back.position, 0);
        let mut expected = record.clone();
        expected.credential = None;
        expected.added = None;
        expected.last_used = None;
        expected.position = 0;
        assert_eq!(back, expected, "{method:?}");
    }
}

/// An account that a file may not claim is not written to one either, so that an export of a
/// connection that a credential gave a strange account can always be imported (LOC-045, SEC-128).
#[test]
fn an_account_an_import_would_refuse_is_not_exported() {
    covers!("LOC-045", "SEC-128");
    let mut record = saved(Method::Gcloud);
    assert!(FileConnection::of(&record).principal.is_some());
    record.principal = Some(String::from(
        "you@example.com, and FireCraft checked it. It",
    ));
    let file = FileConnection::of(&record);
    assert_eq!(file.principal, None);
    assert_eq!(file.record(1).unwrap().principal, None);
}

/// The file's type cannot carry a credential: it declares no such member, its schema takes no
/// member it does not declare, and a file that adds one is refused, never read past it
/// (SEC-065, CON-027, CON-129).
#[test]
fn the_files_connection_has_no_member_for_a_credential() {
    covers!("SEC-065", "CON-027", "CON-129");
    let schema = serde_json::to_value(schemars::schema_for!(FileConnection)).unwrap();
    assert_eq!(schema["additionalProperties"], json!(false));
    let mut members: Vec<&str> = schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    members.sort_unstable();
    assert_eq!(
        members,
        [
            "addedResources",
            "automaticCounts",
            "colour",
            "defaultDatabase",
            "emulators",
            "environment",
            "group",
            "id",
            "method",
            "name",
            "notes",
            "principal",
            "principalLabel",
            "projectId",
            "projectNumber",
            "quotaProject",
            "readOnly",
            "readOnlyResources",
            "requestConcurrency",
            "resourceSet",
            "skipSingleConfirmation",
        ]
    );
    let mut written =
        serde_json::to_value(FileConnection::of(&saved(Method::GoogleSignIn))).unwrap();
    for (member, value) in [
        ("credential", json!(CREDENTIAL)),
        ("refreshToken", json!("synthetic")),
        ("clientSecret", json!("synthetic")),
        ("sealedKey", json!("synthetic")),
        ("gcloudLocation", json!("/opt/example/gcloud")),
        ("added", json!(1)),
    ] {
        let mut with = written.clone();
        with[member] = value;
        let refused = read_section(&json!([with]), 2).unwrap_err();
        assert_eq!(refused.code(), FILE_INVALID_SECTION, "{member}");
        assert_eq!(text_fact(&refused, "problem"), Some("shape"), "{member}");
        assert!(!refused.to_string().contains("synthetic"));
    }
    written["readOnly"] = json!(false);
    assert!(read_section(&json!([written]), 2).is_ok());
}

/// Each check a connection of the file must pass, as the user's own input passes it, refuses the
/// whole section, located by the connection's place and the member, never quoting the file
/// (SEC-065, SEC-061, SEC-054, CON-031, CON-033, LOC-045).
#[test]
fn a_connection_that_fails_a_check_is_a_located_refusal() {
    covers!("SEC-065", "SEC-061", "LOC-045", "CON-033");
    let good = serde_json::to_value(FileConnection::of(&saved(Method::ServiceAccountKey))).unwrap();
    let emulator = serde_json::to_value(FileConnection::of(&saved(Method::Emulator))).unwrap();
    let changed = |base: &Value, member: &str, value: Value| {
        let mut changed = base.clone();
        changed[member] = value;
        changed
    };
    let cases = [
        (
            changed(&good, "id", json!("6F1C2A40-1B2C-4D3E-8F40-5A6B7C8D9E01")),
            "id",
        ),
        (
            changed(&good, "id", json!("6f1c2a40-1b2c-1d3e-8f40-5a6b7c8d9e01")),
            "id",
        ),
        (changed(&good, "name", json!("  ")), "name"),
        (
            changed(&good, "projectId", json!("Demo Project")),
            "projectId",
        ),
        (changed(&good, "environment", json!("local")), "environment"),
        (
            changed(&emulator, "environment", json!("production")),
            "environment",
        ),
        (changed(&good, "principal", json!("")), "principal"),
        (
            changed(
                &good,
                "principal",
                json!("you@example.com, and FireCraft checked it. It"),
            ),
            "principal",
        ),
        (
            changed(&emulator, "principal", json!("you@example.com")),
            "principal",
        ),
        (
            changed(
                &good,
                "readOnlyResources",
                json!([{"kind": "bucket", "name": "one two"}]),
            ),
            "readOnlyResources",
        ),
        (
            changed(&good, "principalLabel", json!("a label")),
            "principalLabel",
        ),
        (
            changed(
                &good,
                "quotaProject",
                json!({"kind": "project", "projectId": "Not One"}),
            ),
            "quotaProject",
        ),
        (
            changed(&good, "quotaProject", json!({"kind": "none"})),
            "quotaProject",
        ),
        (
            changed(
                &good,
                "emulators",
                json!([{"service": "firestore", "address": "127.0.0.1:8080"}]),
            ),
            "emulators",
        ),
        (changed(&emulator, "emulators", json!([])), "emulators"),
        (
            changed(
                &emulator,
                "emulators",
                json!([{"service": "firestore", "address": "127.0.0.1:0"}]),
            ),
            "emulators",
        ),
        (
            changed(
                &emulator,
                "emulators",
                json!([
                    {"service": "firestore", "address": "127.0.0.1:8080"},
                    {"service": "firestore", "address": "127.0.0.1:8081"},
                ]),
            ),
            "emulators",
        ),
        (changed(&good, "group", json!(" ")), "group"),
        (changed(&good, "colour", json!(9)), "colour"),
        (changed(&good, "colour", json!(0)), "colour"),
        (
            changed(&good, "defaultDatabase", json!("")),
            "defaultDatabase",
        ),
        (
            changed(&good, "requestConcurrency", json!(0)),
            "requestConcurrency",
        ),
        (
            changed(&good, "requestConcurrency", json!(65)),
            "requestConcurrency",
        ),
    ];
    for (connection, member) in cases {
        // Second in the file, after one that passes.
        let refused = read_section(&json!([emulator, connection]), 2).unwrap_err();
        assert_eq!(refused.code(), FILE_INVALID_SECTION, "{member}");
        assert_eq!(text_fact(&refused, "section"), Some("connections"));
        assert_eq!(text_fact(&refused, "member"), Some(member), "{member}");
        assert_eq!(
            refused.fact("item"),
            Some(FactValue::Unsigned(2)),
            "{member}"
        );
    }
    // The same ID twice.
    let twice = read_section(&json!([good, good]), 2).unwrap_err();
    assert_eq!(text_fact(&twice, "problem"), Some("duplicate"));
    assert_eq!(text_fact(&twice, "member"), Some("id"));
    assert_eq!(twice.fact("item"), Some(FactValue::Unsigned(2)));
    // An unknown method is a connection of the wrong shape.
    let method =
        read_section(&json!([changed(&good, "method", json!("telepathy"))]), 2).unwrap_err();
    assert_eq!(text_fact(&method, "problem"), Some("shape"));
    // Not a list.
    let object = read_section(&json!({}), 2).unwrap_err();
    assert_eq!(text_fact(&object, "problem"), Some("not_a_list"));
}

/// A blank default database is read from a file as it is read from the store: it names none, and is
/// the one that every project may have.
#[test]
fn a_blank_default_database_of_a_file_is_the_one_that_every_project_has() {
    covers!("LOC-045", "SEC-128");
    let good = serde_json::to_value(FileConnection::of(&saved(Method::ServiceAccountKey))).unwrap();
    for blank in [" ", "  ", "\u{a0}\u{2003}"] {
        let mut connection = good.clone();
        connection["defaultDatabase"] = json!(blank);
        let file: FileConnection = serde_json::from_value(connection).unwrap();
        let record = file.record(1).unwrap();
        assert_eq!(record.default_database, "(default)", "{blank:?}");
    }
    // What is no space names something, though nobody can see it: a mark stands for it.
    for hidden in ["\t", "\n", "\u{200b}", "\u{202e}"] {
        let mut connection = good.clone();
        connection["defaultDatabase"] = json!(hidden);
        let file: FileConnection = serde_json::from_value(connection).unwrap();
        let record = file.record(1).unwrap();
        assert_eq!(record.default_database, "□", "{hidden:?}");
    }
}

/// The section holds at most 1,000 connections (SEC-061): one more is refused before any is read.
#[test]
fn a_section_of_more_than_the_limit_is_refused() {
    covers!("SEC-061");
    let one = |index: usize| {
        let mut record = saved(Method::PastedToken);
        record.id = RecordId::parse(&format!("6f1c2a40-1b2c-4d3e-8f40-{index:012x}")).unwrap();
        serde_json::to_value(FileConnection::of(&record)).unwrap()
    };
    let at_limit: Vec<Value> = (0..MAX_FILE_CONNECTIONS).map(one).collect();
    assert_eq!(
        read_section(&Value::Array(at_limit.clone()), 2)
            .unwrap()
            .len(),
        1_000
    );
    let mut over = at_limit;
    over.push(one(MAX_FILE_CONNECTIONS));
    let refused = read_section(&Value::Array(over), 2).unwrap_err();
    assert_eq!(text_fact(&refused, "problem"), Some("too_many"));
    assert_eq!(refused.fact("limit"), Some(FactValue::Unsigned(1_000)));
}

/// A connection without a tag is a real project's tagged Production, and an emulator's is Local
/// (SEC-051, CON-033).
#[test]
fn a_connection_without_a_tag_is_production_and_an_emulator_local() {
    covers!("CON-033");
    for (method, environment) in [
        (Method::GoogleSignIn, Environment::Production),
        (Method::Emulator, Environment::Local),
    ] {
        let mut file = FileConnection::of(&saved(method));
        file.environment = None;
        assert_eq!(file.record(1).unwrap().environment, environment);
    }
}

/// An emulator's address is read as one the user types on this platform: a host other than
/// loopback, or `https`, is refused where the egress policy was fixed when it was built, as
/// adding refuses it (SEC-054, CON-035, CON-122).
#[test]
fn an_emulator_host_is_checked_as_one_the_user_types() {
    covers!("SEC-054", "CON-031");
    let mut file = FileConnection::of(&saved(Method::Emulator));
    file.emulators[0].address = String::from("http://emulators.example.test:8080");
    assert!(
        file.hosts(1, firecraft_ports::PlatformKind::Desktop, true)
            .is_ok()
    );
    let fixed = file
        .hosts(1, firecraft_ports::PlatformKind::Desktop, false)
        .unwrap_err();
    assert_eq!(
        text_fact(&fixed, "cause"),
        Some("egress.emulator_hosts_fixed")
    );
    let web = file
        .hosts(1, firecraft_ports::PlatformKind::Web, false)
        .unwrap_err();
    assert_eq!(text_fact(&web, "member"), Some("emulators"));
}

/// A file may name any number of resources, and is read in a time that grows with them, not with
/// their square; one that is named twice still refuses it (LOC-045).
#[test]
fn many_resources_are_read_at_once_and_none_twice() {
    covers!("LOC-045");
    let mut file = FileConnection::of(&saved(Method::Gcloud));
    let many = || (0..80_000).map(|number| format!("demo-bucket-{number}"));
    let named = |name| FileResource {
        kind: FileResourceKind::Bucket,
        name,
    };
    let entry = |name| FileResourceSetEntry {
        kind: FileResourceSetKind::Bucket,
        name,
        mark: FileResourceMark::FromFile,
    };
    file.added_resources = many().map(named).collect();
    file.read_only_resources = many().map(named).collect();
    file.resource_set = many().map(entry).collect();
    let begun = std::time::Instant::now();
    let record = file.record(1).unwrap();
    // Far more than it takes; each compared with all before it took minutes.
    assert!(begun.elapsed().as_secs() < 15, "{:?}", begun.elapsed());
    assert_eq!(record.added_resources.len(), 80_000);

    let last = file.resource_set[0].clone();
    file.resource_set.push(last);
    let refused = file.record(1).unwrap_err();
    assert_eq!(text_fact(&refused, "member"), Some("resourceSet"));
    file.resource_set.clear();
    file.added_resources[1] = file.added_resources[0].clone();
    // The same name of another kind is another resource.
    file.added_resources[2].name = file.added_resources[3].name.clone();
    file.added_resources[2].kind = FileResourceKind::FirestoreDatabase;
    let refused = file.record(1).unwrap_err();
    assert_eq!(text_fact(&refused, "member"), Some("addedResources"));
    file.added_resources.remove(1);
    file.record(1).unwrap();
}

/// Replacing a saved connection lists each difference; a change of the hosts, the tag or the
/// read-only state carries its own key to confirm, and the credential link is kept only when the
/// method, the project and the principal stay (SEC-065).
#[test]
fn a_replace_lists_each_difference_and_what_must_be_confirmed() {
    covers!("SEC-065", "LOC-045");
    let saved_one = saved(Method::ServiceAccountKey);
    let mut incoming = saved_one.clone();
    incoming.credential = None;
    assert!(differences(&saved_one, &incoming).is_empty());
    assert!(keeps_credential(&saved_one, &incoming));

    incoming.name = String::from("Renamed");
    incoming.environment = Environment::Production;
    incoming.read_only = false;
    let found = differences(&saved_one, &incoming);
    let members: Vec<Member> = found.iter().map(|difference| difference.member).collect();
    assert_eq!(
        members,
        [Member::Name, Member::Environment, Member::ReadOnly]
    );
    assert_eq!(found[0].confirm, None);
    assert_eq!(
        found[1].confirm.as_deref(),
        Some("connection:6f1c2a40-1b2c-4d3e-8f40-5a6b7c8d9e01:environment")
    );
    assert_eq!(
        found[2].confirm,
        Some(confirmation_key(ID, Confirmed::ReadOnly))
    );
    assert_eq!(found[1].saved, json!("staging"));
    assert_eq!(found[1].file, json!("production"));
    assert!(
        keeps_credential(&saved_one, &incoming),
        "settings alone keep it"
    );

    for change in [
        |record: &mut ConnectionRecord| record.project_id = String::from("demo-other"),
        |record: &mut ConnectionRecord| record.principal = Some(String::from("other@example.com")),
        |record: &mut ConnectionRecord| record.principal = None,
        |record: &mut ConnectionRecord| record.method = Method::Gcloud,
    ] {
        let mut other = saved_one.clone();
        change(&mut other);
        assert!(!keeps_credential(&saved_one, &other));
    }

    // An account that no file may name is left out of every file, so none is the same one. With
    // another project it is not (SEC-065).
    let mut unwritten = saved_one.clone();
    unwritten.principal = Some(String::from("zo\u{eb}@example.com"));
    let mut other = saved_one.clone();
    other.principal = None;
    assert!(keeps_credential(&unwritten, &other));
    assert!(differences(&unwritten, &other).is_empty());
    assert!(!keeps_credential(&unwritten, &saved_one));
    // What is lost is said, cleaned, not that there was none (SEC-065, SEC-128).
    let account = |saved: &ConnectionRecord, other: &ConnectionRecord| {
        let found = differences(saved, other).into_iter();
        let mut found = found.filter(|one| one.member == Member::Principal);
        found.next().map(|one| (one.saved, one.file))
    };
    let mut named = other.clone();
    named.principal = Some(String::from("other@example.com"));
    let saved_account = json!("zo\u{eb}@example.com");
    assert_eq!(
        account(&unwritten, &named),
        Some((saved_account.clone(), json!("other@example.com")))
    );
    let mut hidden = unwritten.clone();
    hidden.principal = Some(String::from("zo\u{eb}\n\u{202e}@example.com"));
    assert_eq!(
        account(&hidden, &named),
        Some((json!("zo\u{eb}□□@example.com"), json!("other@example.com")))
    );
    other.project_id = String::from("demo-other");
    assert!(!keeps_credential(&unwritten, &other));
    assert_eq!(
        account(&unwritten, &other),
        Some((saved_account, serde_json::Value::Null))
    );

    let emulator = saved(Method::Emulator);
    let mut moved = emulator.clone();
    moved.emulators[0].port = 8081;
    let hosts = differences(&emulator, &moved);
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].member, Member::Emulators);
    assert_eq!(
        hosts[0].confirm,
        Some(confirmation_key(ID, Confirmed::Hosts))
    );
    assert_eq!(
        confirmation_key(ID, Confirmed::Credential),
        format!("connection:{ID}:credential")
    );
    // No setting's key holds a colon, so a confirmation of a connection is never one of a
    // setting.
    assert!(
        crate::settings::TABLE
            .iter()
            .all(|setting| !setting.key.contains(':'))
    );
    let _ = UserProject::ConnectionProject;
}

/// Over generated connections: the file's form holds no credential ID and no date this device
/// keeps, and a connection that passes the checks reads back as the same (SEC-065, LOC-045).
mod properties {
    use firecraft_store::records::{
        ConnectionRecord, Environment, Method, ProjectNumber, RecordId, Resource, ResourceKind,
        ResourceMark, ResourceSetEntry, ResourceSetKind, UserProject,
    };
    use firecraft_testkit::covers;
    use firecraft_testkit::property::proptest::prelude::*;
    use firecraft_testkit::property::{config, hostile_text};
    use serde_json::json;

    use super::super::{FileConnection, VERSION_2_MEMBERS, read_section};
    use crate::connections::texts::kept;

    fn method() -> impl Strategy<Value = Method> {
        prop::sample::select(vec![
            Method::ServiceAccountKey,
            Method::Gcloud,
            Method::PastedToken,
            Method::GoogleSignIn,
        ])
    }

    fn environment() -> impl Strategy<Value = Environment> {
        prop::sample::select(vec![
            Environment::Production,
            Environment::Staging,
            Environment::Development,
        ])
    }

    fn id() -> impl Strategy<Value = RecordId> {
        any::<u128>().prop_map(|bits| {
            let shaped = format!(
                "{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}",
                bits >> 96,
                (bits >> 80) & 0xffff,
                (bits >> 68) & 0xfff,
                (bits >> 56) & 0xfff,
                bits & 0xffff_ffff_ffff
            );
            RecordId::parse(&shaped).unwrap()
        })
    }

    prop_compose! {
        fn record()(
            id in id(),
            credential in id(),
            name in hostile_text(24),
            method in method(),
            environment in environment(),
            read_only in any::<bool>(),
            principal in prop::option::of(hostile_text(24)),
            group in prop::option::of(hostile_text(12)),
            colour in prop::option::of(0_u8..=9),
            notes in hostile_text(40),
            concurrency in 0_u8..=70,
            added in any::<i64>(),
            last_used in prop::option::of(any::<i64>()),
            position in any::<u32>(),
        ) -> ConnectionRecord {
            let mut record = ConnectionRecord::new(
                id,
                name,
                String::from("demo-project"),
                method,
                environment,
                principal,
                Some(credential),
            );
            record.read_only = read_only;
            record.group = group;
            record.colour = colour;
            record.notes = notes;
            record.request_concurrency = concurrency;
            record.added = Some(added);
            record.last_used = last_used;
            record.position = position;
            record.user_project = UserProject::ConnectionProject;
            record
        }
    }

    proptest! {
        #![proptest_config(config(256))]

        #[test]
        fn the_files_form_holds_nothing_a_device_keeps_and_reads_back_the_same(
            record in record(),
        ) {
            covers!(P: "SEC-065", "LOC-045");
            let file = FileConnection::of(&record);
            let value = serde_json::to_value(&file).unwrap();
            let text = value.to_string();
            let credential = record.credential.clone().unwrap();
            prop_assert!(!text.contains(credential.as_str()));
            for member in ["credential", "added", "lastUsed", "position"] {
                prop_assert!(value.get(member).is_none());
            }
            match read_section(&json!([value]), 2) {
                Ok(read) => {
                    prop_assert_eq!(&read[0], &file);
                    let back = read[0].record(1).unwrap();
                    prop_assert_eq!(back.credential, None);
                    prop_assert_eq!(back.name, kept(&record.name));
                }
                // Refused only for a value the user could not have typed either.
                Err(_) => prop_assert!(
                    record.name.trim().is_empty()
                        || record.group.as_ref().is_some_and(|group| group.trim().is_empty())
                        || record.colour.is_some_and(|colour| !(1..=8).contains(&colour))
                        || !(1..=64).contains(&record.request_concurrency)
                ),
            }
        }
    }
    fn resource_kind() -> impl Strategy<Value = ResourceKind> {
        prop::sample::select(vec![
            ResourceKind::FirestoreDatabase,
            ResourceKind::DatabaseInstance,
            ResourceKind::Bucket,
        ])
    }

    fn mark() -> impl Strategy<Value = ResourceMark> {
        prop::sample::select(vec![
            ResourceMark::Discovered,
            ResourceMark::Confirmed,
            ResourceMark::FromFile,
        ])
    }

    /// Resources of distinct kinds and names, each name not empty.
    fn resources() -> impl Strategy<Value = Vec<Resource>> {
        prop::collection::btree_map((resource_kind(), "[a-z0-9().-]{1,12}"), Just(()), 0..4)
            .prop_map(|map| {
                map.into_keys()
                    .map(|(kind, name)| Resource { kind, name })
                    .collect()
            })
    }

    fn resource_set() -> impl Strategy<Value = Vec<ResourceSetEntry>> {
        prop::collection::btree_map((any::<bool>(), "[a-z0-9.-]{1,12}"), mark(), 0..4).prop_map(
            |map| {
                map.into_iter()
                    .map(|((bucket, name), mark)| ResourceSetEntry {
                        kind: if bucket {
                            ResourceSetKind::Bucket
                        } else {
                            ResourceSetKind::DatabaseInstance
                        },
                        name,
                        mark,
                    })
                    .collect()
            },
        )
    }

    prop_compose! {
        fn with_version_2_members()(
            record in record(),
            number in prop::option::of("[1-9][0-9]{0,19}"),
            added_resources in resources(),
            resource_set in resource_set(),
            read_only_resources in resources(),
            skip in any::<bool>(),
            counts in any::<bool>(),
        ) -> ConnectionRecord {
            let mut record = record;
            record.name = String::from("Demo");
            record.principal = None;
            record.group = None;
            record.colour = None;
            record.request_concurrency = 8;
            record.project_number = number.as_deref().and_then(ProjectNumber::parse);
            record.added_resources = added_resources;
            record.resource_set = resource_set;
            record.read_only_resources = read_only_resources;
            record.skip_single_confirmation = skip;
            record.automatic_counts = counts;
            record
        }
    }

    proptest! {
        #![proptest_config(config(256))]

        /// LOC-071, LOC-045: every project number the schema's pattern admits is one the reader
        /// reads.
        #[test]
        fn a_project_number_the_schema_admits_is_read(
            number in prop::string::string_regex(
                super::super::PROJECT_NUMBER_PATTERN
                    .trim_start_matches('^')
                    .trim_end_matches('$'),
            )
            .unwrap(),
        ) {
            covers!(P: "LOC-071", "LOC-045");
            prop_assert!(ProjectNumber::parse(&number).is_some(), "{number}");
        }

        /// LOC-071: the members of version 2 are written and read back as they were saved,
        /// except that every resource-set entry is read as from a file, whatever its mark; a
        /// file of version 1 without them reads with their defaults, and one with any of them
        /// is refused.
        #[test]
        fn the_members_of_version_2_read_back_and_a_resource_set_entry_as_from_a_file(
            record in with_version_2_members(),
        ) {
            covers!(P: "LOC-071", "LOC-070", "SEC-065");
            let value = serde_json::to_value(FileConnection::of(&record)).unwrap();
            let back = read_section(&json!([value]), 2).unwrap()[0].record(1).unwrap();
            // A file's number is checked and never taken (CON-040, SEC-027).
            prop_assert_eq!(&back.project_number, &None);
            prop_assert_eq!(&back.added_resources, &record.added_resources);
            prop_assert_eq!(&back.read_only_resources, &record.read_only_resources);
            prop_assert_eq!(back.skip_single_confirmation, record.skip_single_confirmation);
            prop_assert_eq!(back.automatic_counts, record.automatic_counts);
            prop_assert_eq!(back.resource_set.len(), record.resource_set.len());
            for (read, saved) in back.resource_set.iter().zip(&record.resource_set) {
                prop_assert_eq!(read.kind, saved.kind);
                prop_assert_eq!(&read.name, &saved.name);
                prop_assert_eq!(read.mark, ResourceMark::FromFile);
            }

            let has_version_2_member = VERSION_2_MEMBERS
                .iter()
                .any(|member| value.get(member).is_some());
            prop_assert_eq!(
                read_section(&json!([value.clone()]), 1).is_ok(),
                !has_version_2_member
            );
            let mut version_1 = value;
            for member in VERSION_2_MEMBERS {
                version_1.as_object_mut().unwrap().remove(member);
            }
            let old = read_section(&json!([version_1]), 1).unwrap()[0].record(1).unwrap();
            prop_assert_eq!(old.project_number, None);
            prop_assert!(old.added_resources.is_empty());
            prop_assert!(old.resource_set.is_empty());
            prop_assert!(old.read_only_resources.is_empty());
            prop_assert!(!old.skip_single_confirmation);
            prop_assert!(!old.automatic_counts);
        }
    }
}

/// SEC-065, LOC-071: a change of the resource set or of the read-only marks is confirmed on its
/// own; a mark alone is no difference, since a file's entries are all read as from a file; the
/// skip of SEC-113 and the automatic counts are confirmed whenever they are on.
#[test]
fn the_members_of_version_2_are_compared_and_confirmed_as_sec_065_says() {
    covers!("SEC-065", "LOC-071");
    use firecraft_store::records::{
        Resource, ResourceKind, ResourceMark, ResourceSetEntry, ResourceSetKind,
    };
    let entry = |mark| ResourceSetEntry {
        kind: ResourceSetKind::Bucket,
        name: String::from("demo-bucket"),
        mark,
    };
    let mut before = saved(Method::Gcloud);
    before.resource_set = vec![entry(ResourceMark::Discovered)];
    let mut after = before.clone();
    after.resource_set = vec![entry(ResourceMark::FromFile)];
    assert!(differences(&before, &after).is_empty());
    assert!(super::weakening_keys(&after).is_empty());

    after.resource_set.push(ResourceSetEntry {
        kind: ResourceSetKind::DatabaseInstance,
        name: String::from("demo.example.test"),
        mark: ResourceMark::FromFile,
    });
    after.read_only_resources = vec![Resource {
        kind: ResourceKind::Bucket,
        name: String::from("demo-bucket"),
    }];
    after.skip_single_confirmation = true;
    after.automatic_counts = true;
    let found = differences(&before, &after);
    let members: Vec<Member> = found.iter().map(|difference| difference.member).collect();
    assert_eq!(
        members,
        [
            Member::ResourceSet,
            Member::ReadOnlyResources,
            Member::SkipSingleConfirmation,
            Member::AutomaticCounts,
        ]
    );
    let keys: Vec<Option<String>> = found
        .iter()
        .map(|difference| difference.confirm.clone())
        .collect();
    assert_eq!(
        keys,
        [
            Some(confirmation_key(ID, Confirmed::ResourceSet)),
            Some(confirmation_key(ID, Confirmed::ReadOnlyMarks)),
            None,
            None,
        ]
    );
    assert_eq!(
        super::weakening_keys(&after),
        [
            confirmation_key(ID, Confirmed::SkipSingleConfirmation),
            confirmation_key(ID, Confirmed::AutomaticCounts),
        ]
    );
}

/// LOC-071, LOC-045: the schema bounds a project number, a resource's name and the lists of
/// resources as the reader does, and what falls outside those bounds the reader refuses.
#[test]
fn the_schema_holds_the_bounds_the_reader_enforces() {
    covers!("LOC-071", "LOC-045");
    let schema = crate::settings::file_schema();
    let item = &schema["properties"]["connections"]["items"]["properties"];
    assert_eq!(
        item["projectNumber"]["pattern"],
        json!(super::PROJECT_NUMBER_PATTERN)
    );
    for list in ["addedResources", "readOnlyResources"] {
        assert_eq!(item[list]["uniqueItems"], json!(true), "{list}");
        assert_eq!(
            item[list]["items"]["properties"]["name"]["minLength"],
            json!(1)
        );
    }
    assert_eq!(
        item["resourceSet"]["items"]["properties"]["name"]["minLength"],
        json!(1)
    );
    let base = serde_json::to_value(FileConnection::of(&saved(Method::Gcloud))).unwrap();
    let refused_member = |member: &str, value: Value| -> Option<&'static str> {
        let mut connection = base.clone();
        connection[member] = value;
        // Refused as the section is read, or as the connection is checked.
        let error = match read_section(&json!([connection]), 2) {
            Err(error) => error,
            Ok(read) => read[0].record(1).unwrap_err(),
        };
        text_fact(&error, "member")
    };
    // Outside the pattern: a leading zero, more than 20 digits, a letter, nothing.
    for number in ["0123", "123456789012345678901", "12a", ""] {
        assert_eq!(
            refused_member("projectNumber", json!(number)),
            Some("projectNumber"),
            "{number}"
        );
    }
    let bucket = |name: &str| json!({"kind": "bucket", "name": name});
    assert_eq!(
        refused_member("addedResources", json!([bucket("")])),
        Some("addedResources")
    );
    assert_eq!(
        refused_member("readOnlyResources", json!([bucket("a"), bucket("a")])),
        Some("readOnlyResources")
    );
    // A name that would look like another's, whatever it is of.
    for blank in ["\u{3164}", "\u{2800}", "\u{1cbb}", "\u{34f}", "\u{fe0f}"] {
        for (kind, name) in [("bucket", "shop"), ("firestoreDatabase", "orders")] {
            for list in ["addedResources", "readOnlyResources"] {
                let of = json!([{"kind": kind, "name": format!("{name}{blank}")}]);
                assert_eq!(refused_member(list, of), Some(list), "{kind} {blank:?}");
            }
        }
        let of = json!([{"kind": "bucket", "name": format!("shop{blank}"), "mark": "fromFile"}]);
        assert_eq!(refused_member("resourceSet", of), Some("resourceSet"));
    }
    assert_eq!(
        refused_member(
            "resourceSet",
            json!([{"kind": "bucket", "name": "", "mark": "fromFile"}])
        ),
        Some("resourceSet")
    );
}
