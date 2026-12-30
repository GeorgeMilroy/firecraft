//! The rules of a connection's resources as plain functions: the scope a record gives its
//! credential (SEC-027, LOC-070), and what an added resource may be (CON-042, FS-004).

use std::sync::Arc;

use firecraft_model::Category;
use firecraft_ports::{DestinationClass, EgressPolicy, HttpRequest, Method, Url};
use firecraft_store::records::{
    ConnectionRecord, Environment, Method as Kind, ProjectNumber, RecordId, ResourceKind,
    ResourceMark, ResourceSetEntry, ResourceSetKind,
};
use firecraft_testkit::covers;

use super::{
    NAME_INVALID, NOT_AN_INSTANCE, check_bucket, check_database, check_instance_name, check_name,
    instance_host, instance_name, scope_of,
};

fn record() -> ConnectionRecord {
    ConnectionRecord::new(
        RecordId::parse("44444444-0000-4000-8000-000000000004").unwrap(),
        String::from("Demo"),
        String::from("demo-project"),
        Kind::PastedToken,
        Environment::Development,
        None,
        None,
    )
}

fn entry(kind: ResourceSetKind, name: &str, mark: ResourceMark) -> ResourceSetEntry {
    ResourceSetEntry {
        kind,
        name: name.to_owned(),
        mark,
    }
}

/// Whether a request made with the credential of `record` to `url` is admitted by the port.
fn admitted(record: &ConnectionRecord, url: &str) -> bool {
    let request = HttpRequest::new(
        DestinationClass::RealProject,
        Method::Get,
        Url::parse(url).unwrap(),
    )
    .unwrap()
    .with_header("authorization", "Bearer synthetic-token")
    .unwrap()
    .with_scope(Arc::new(scope_of(record)));
    firecraft_ports::http::admit(&EgressPolicy::fixed(), &request).is_ok()
}

/// The scope holds the project, its number once known, and the entries found by discovery or
/// confirmed by the user; an entry from a file reaches nothing until its mark changes.
#[test]
fn a_records_scope_holds_its_project_and_its_usable_resource_set() {
    covers!("SEC-027", "LOC-070");
    let mut record = record();
    record.resource_set = vec![
        entry(
            ResourceSetKind::DatabaseInstance,
            "found-db.firebaseio.com",
            ResourceMark::Discovered,
        ),
        entry(
            ResourceSetKind::Bucket,
            "confirmed-bucket",
            ResourceMark::Confirmed,
        ),
        entry(
            ResourceSetKind::DatabaseInstance,
            "filed-db.firebaseio.com",
            ResourceMark::FromFile,
        ),
        entry(
            ResourceSetKind::Bucket,
            "filed-bucket",
            ResourceMark::FromFile,
        ),
    ];
    assert!(admitted(
        &record,
        "https://firestore.googleapis.com/v1/projects/demo-project/databases"
    ));
    assert!(admitted(&record, "https://found-db.firebaseio.com/a.json"));
    assert!(admitted(
        &record,
        "https://storage.googleapis.com/storage/v1/b/confirmed-bucket/o"
    ));
    assert!(!admitted(&record, "https://filed-db.firebaseio.com/a.json"));
    assert!(!admitted(
        &record,
        "https://storage.googleapis.com/storage/v1/b/filed-bucket/o"
    ));
    let by_number = "https://firestore.googleapis.com/v1/projects/123456789012/databases";
    assert!(
        !admitted(&record, by_number),
        "not before the number is known"
    );
    record.project_number = ProjectNumber::parse("123456789012");
    assert!(admitted(&record, by_number));
    // Confirming the entry from a file by name changes its mark, and it reaches its host.
    record.resource_set[2].mark = ResourceMark::Confirmed;
    assert!(admitted(&record, "https://filed-db.firebaseio.com/a.json"));
}

#[test]
fn an_instance_is_an_https_address_of_an_instance_host_on_the_allow_list() {
    covers!("CON-042");
    for (address, host) in [
        (
            "https://demo-db.europe-west1.firebasedatabase.app",
            "demo-db.europe-west1.firebasedatabase.app",
        ),
        ("https://demo-db.firebaseio.com/", "demo-db.firebaseio.com"),
        ("https://DEMO-DB.firebaseio.com", "demo-db.firebaseio.com"),
    ] {
        assert_eq!(instance_host(address).unwrap(), host, "{address}");
    }
    for address in [
        "http://demo-db.firebaseio.com",
        "https://demo-db.firebaseio.com/path",
        "https://demo-db.firebaseio.com/?ns=other",
        "https://demo-db.firebaseio.com/#x",
        "https://demo-db.firebaseio.com:8443",
        "https://user@demo-db.firebaseio.com",
        "https://firebaseio.com",
        "https://firestore.googleapis.com",
        "https://demo-db.firebaseio.com.example.com",
        "https://localhost:9000",
        "demo-db.firebaseio.com",
        "",
    ] {
        let error = instance_host(address).unwrap_err();
        assert_eq!(error.code(), NOT_AN_INSTANCE, "{address}");
        assert_eq!(error.category(), Category::InvalidInput);
        assert!(error.facts().is_empty(), "nothing of the text: {address}");
    }
    assert_eq!(
        instance_name("demo-db.europe-west1.firebasedatabase.app"),
        "demo-db"
    );
}

#[test]
fn a_name_that_cannot_be_one_is_refused() {
    covers!("CON-042", "SEC-110", "SEC-128");
    check_instance_name("demo-db").unwrap();
    for name in ["", "Demo", "demo.db", "-demo", "demo-", "demo db"] {
        assert_eq!(
            check_instance_name(name).unwrap_err().code(),
            NAME_INVALID,
            "{name:?}"
        );
    }
    check_bucket("demo-project.firebasestorage.app").unwrap();
    let marks = |count: usize| format!("shop{}", "\u{301}".repeat(count));
    check_bucket(&marks(8)).unwrap();
    for (name, rule, limit) in [
        ("", "empty", None),
        ("a b", "spaces", None),
        ("a/b", "slash", None),
        ("a\nb", "hidden_character", None),
        ("shop\u{200d}", "hidden_character", None),
        ("shop\u{3164}", "hidden_character", None),
        ("shop\u{2800}", "hidden_character", None),
        ("shop\u{1cbb}", "hidden_character", None),
        ("shop\u{34f}", "hidden_character", None),
        ("shop\u{fe0f}", "hidden_character", None),
        (&marks(9), "marks", Some(8)),
        (&"b".repeat(223), "too_long", Some(222)),
    ] {
        let refused = check_name(&record(), ResourceKind::Bucket, name).unwrap_err();
        assert_eq!(refused.code(), NAME_INVALID, "{name:?}");
        let said = refused.fact("rule").and_then(|fact| fact.as_text());
        assert_eq!(said, Some(rule), "{name:?}");
        let said = refused.fact("limit").map(|fact| fact.to_string());
        assert_eq!(
            said,
            limit.map(|limit: usize| limit.to_string()),
            "{name:?}"
        );
    }
    let record = record();
    check_database(&record, "(default)").unwrap();
    check_database(&record, "orders-eu").unwrap();
    for id in [
        "Orders",
        "ab",
        "1orders",
        "orders-",
        "../x",
        "orders\u{3164}",
        "orders\u{fe0f}",
        "orders□",
    ] {
        let error = check_database(&record, id).unwrap_err();
        assert_eq!(
            error.code().as_str(),
            "firestore.database_id_invalid",
            "{id}"
        );
    }
}
