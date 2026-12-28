//! The client against the scripted HTTP client: the addresses of FS-306, the requests and
//! their bodies, the reading of each answer, the counts for the meter, and the outcomes of a
//! commit under the retries of ARC-053.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the lengths and counts here are small and fixed by the test"
)]

use firecraft_model::Category;
use firecraft_model::firestore::{
    CollectionPath, DocumentPath, Edition, FieldPath, Map, Timestamp, Value, check_id,
};
use firecraft_ports::egress::MAX_URL_LEN;
use firecraft_ports::{DestinationClass, EgressPolicy, Method};
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};

use super::address::request_line_len;
use super::support::{Rig, collection, document, emulator, google, name, project};
use super::{
    ADDRESS_TOO_LONG, Attribute, COLLECTION_PAGE_SIZE, COMMIT_ANSWER_LIMIT, CommitOutcome, Counts,
    DataAccess, DatabaseMode, Destination, EMULATOR_REQUEST_LINE_LIMIT, EMULATOR_REQUESTS, Entry,
    FirestoreDatabase, FirestoreError, LISTING_ANSWER_LIMIT, PageToken, PlaceStep, Precondition,
    Write, batch_get, batch_get_request, commit, commit_request, encode_id, list_collection_ids,
    list_collection_ids_request, list_databases, list_documents, list_documents_request,
    list_with_missing, list_with_missing_request, write_shapes,
};
use crate::refusal::RefusalKind;
use crate::retry::support::{Piece, Scripted, Step, retrier, run_advancing};
use crate::retry::{Idempotence, RetryWait, commit_idempotence};
use firecraft_ports::Clock;
use firecraft_ports::fakes::{FakeClock, FakeRandom};

fn page_size(size: u32) -> std::num::NonZeroU32 {
    std::num::NonZeroU32::new(size).unwrap()
}

/// The path and query of a request, as its request line carries them.
fn target(request: &firecraft_ports::HttpRequest) -> String {
    let url = request.url();
    match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    }
}

fn body(request: &firecraft_ports::HttpRequest) -> String {
    String::from_utf8(request.body().to_vec()).unwrap()
}

// ----- addresses (FS-306) ----------------------------------------------------------------------

#[test]
fn each_id_is_percent_encoded_byte_by_byte_but_for_the_unreserved_characters() {
    covers!("FS-306");
    for (id, encoded) in [
        ("per%cent", "per%25cent"),
        ("hash#tag", "hash%23tag"),
        ("what?", "what%3F"),
        ("with space", "with%20space"),
        ("plus+sign", "plus%2Bsign"),
        ("café", "caf%C3%A9"),
        ("a.b", "a.b"),
        ("A-z_0~9", "A-z_0~9"),
        ("a:b/c", "a%3Ab%2Fc"),
    ] {
        assert_eq!(encode_id(id), encoded);
    }
    let built = list_with_missing_request(
        &google(),
        &collection("c/plus+sign/sub"),
        page_size(50),
        None,
    )
    .unwrap();
    assert_eq!(
        built.url().path(),
        "/v1/projects/demo-project/databases/(default)/documents/c/plus%2Bsign/sub"
    );
    // A name in a body is sent unencoded.
    let built = batch_get_request(&google(), &[document("c/plus+sign")], None).unwrap();
    assert_eq!(
        body(&built),
        format!(r#"{{"documents":["{}"]}}"#, name("c/plus+sign"))
    );
    // `.` and `..` cannot be addressed: a URL would read them as steps.
    let dots = DocumentPath::from_segments(vec!["c".to_owned(), "..".to_owned()]).unwrap();
    let error =
        list_collection_ids_request(&google(), Some(&dots), page_size(1), None).unwrap_err();
    assert_eq!(error.category(), Category::InvalidInput);
    assert_eq!(error.code().as_str(), "firestore.address_invalid");
}

/// A collection path `c/d/x…` whose address to `database` has a request line of `length` bytes.
fn path_of_line(database: &FirestoreDatabase, length: usize) -> CollectionPath {
    let with = |size: usize| {
        CollectionPath::from_segments(vec!["c".to_owned(), "d".to_owned(), "x".repeat(size)])
            .unwrap()
    };
    let line = |path: &CollectionPath| {
        let built = list_with_missing_request(database, path, page_size(50), None).unwrap();
        request_line_len(Method::Get, built.url())
    };
    let path = with(1 + length - line(&with(1)));
    assert_eq!(line(&path), length);
    path
}

#[test]
fn an_address_the_destination_would_not_serve_is_refused_before_anything_is_sent() {
    covers!("FS-306");
    // The emulator: a request line of 4,096 bytes is built, one of 4,097 is not (KC-619).
    let at_limit = path_of_line(&emulator(), EMULATOR_REQUEST_LINE_LIMIT);
    assert!(list_with_missing_request(&emulator(), &at_limit, page_size(50), None).is_ok());
    let mut segments = at_limit.segments().to_vec();
    segments.last_mut().unwrap().push('x');
    let over = CollectionPath::from_segments(segments).unwrap();
    let error = list_with_missing_request(&emulator(), &over, page_size(50), None).unwrap_err();
    assert_eq!(error.category(), Category::Unsupported);
    assert_eq!(error.code(), ADDRESS_TOO_LONG);
    // The same address goes to a real database, up to 16 KiB of URL (SEC-020).
    assert!(list_with_missing_request(&google(), &over, page_size(50), None).is_ok());
    let base = list_with_missing_request(&google(), &collection("c/d/x"), page_size(50), None)
        .unwrap()
        .url()
        .as_str()
        .len();
    let fits = |extra: usize| {
        CollectionPath::from_segments(vec!["c".to_owned(), "d".to_owned(), "x".repeat(1 + extra)])
            .unwrap()
    };
    let longest = fits(MAX_URL_LEN - base);
    let built = list_with_missing_request(&google(), &longest, page_size(50), None).unwrap();
    assert_eq!(built.url().as_str().len(), MAX_URL_LEN);
    let error = list_with_missing_request(
        &google(),
        &fits(MAX_URL_LEN - base + 1),
        page_size(50),
        None,
    )
    .unwrap_err();
    assert_eq!(error.code(), ADDRESS_TOO_LONG);
    // A document is read by `batchGet`, whose address holds no name: never too long.
    let deep = DocumentPath::from_segments(vec!["c".to_owned(), "y".repeat(6000)]).unwrap();
    assert!(batch_get_request(&emulator(), &[deep], None).is_ok());
}

/// Whether `path` is one of `pattern`: `{p}` and `{d}` stand for one segment, `{path}` for one
/// or more encoded IDs joined by `/` (an encoded ID holds no `:`).
fn is_form(pattern: &str, path: &str) -> bool {
    let Some(form) = pattern.strip_prefix("/v1/projects/{p}/databases/{d}/") else {
        return false;
    };
    let Some(rest) = path.strip_prefix("/v1/projects/") else {
        return false;
    };
    let Some((project, rest)) = rest.split_once("/databases/") else {
        return false;
    };
    let Some((database, rest)) = rest.split_once('/') else {
        return false;
    };
    if project.is_empty() || project.contains('/') || database.is_empty() {
        return false;
    }
    match form.strip_prefix("documents/{path}") {
        Some(verb) => {
            let Some(ids) = rest.strip_prefix("documents/") else {
                return false;
            };
            let Some(ids) = ids.strip_suffix(verb) else {
                return false;
            };
            !ids.is_empty() && ids.split('/').all(|id| !id.is_empty() && !id.contains(':'))
        }
        None => rest == form,
    }
}

#[test]
fn every_request_to_an_emulator_is_one_of_the_listed_forms_of_its_class() {
    covers!("SEC-060", "CON-128", "CON-032");
    let db = emulator();
    let paths = [document("c/what?"), document("c/d/e/f")];
    let requests = vec![
        list_collection_ids_request(&db, None, COLLECTION_PAGE_SIZE, None).unwrap(),
        list_collection_ids_request(&db, Some(&document("c/a:b")), page_size(1), None).unwrap(),
        list_with_missing_request(
            &db,
            &collection("c/d/e"),
            page_size(50),
            Some(&PageToken::new("t".to_owned())),
        )
        .unwrap(),
        batch_get_request(&db, &paths, None).unwrap(),
        commit_request(
            &db,
            &[Write::Delete {
                path: document("c/d"),
                precondition: Precondition::Exists,
            }],
        )
        .unwrap(),
    ];
    let requests = requests
        .into_iter()
        .chain(query_requests(&db))
        .collect::<Vec<_>>();
    for request in &requests {
        assert_eq!(request.class(), DestinationClass::Emulator);
        let path = request.url().path();
        assert!(
            EMULATOR_REQUESTS
                .iter()
                .any(|(method, form)| *method == request.method() && is_form(form, path)),
            "{:?} {path} is on no list",
            request.method()
        );
        // The admin token is the connection's transport's to attach (CON-032): no credential here.
        assert!(
            request
                .headers()
                .iter()
                .all(|header| !header.is_credential())
        );
        assert_eq!(
            EgressPolicy::fixed().check(request.url()).unwrap().class(),
            DestinationClass::Emulator
        );
    }
    // A form not on the list is told apart.
    assert!(
        !EMULATOR_REQUESTS
            .iter()
            .any(|(method, form)| *method == Method::Get
                && is_form(
                    form,
                    "/v1/projects/demo-project/databases/(default)/documents:batchGet"
                ))
    );
}

/// A page and an aggregation, at the root and under a document, to `db`.
fn query_requests(db: &FirestoreDatabase) -> Vec<firecraft_ports::HttpRequest> {
    use firecraft_model::firestore::query::{
        Aggregation, AggregationFunction, ParentSegment, Query, Target,
    };

    use super::query::tests::{aggregation_of, page_of};
    use super::{run_aggregation_request, run_query_request};

    let mut requests = Vec::new();
    for parent in [Vec::new(), vec!["c", "what?", "e", "f"]] {
        let mut query = Query::new(Target::collection("x").unwrap());
        query.target.parent = parent
            .into_iter()
            .map(|id| ParentSegment::Id(id.to_owned()))
            .collect();
        requests.push(run_query_request(db, &page_of(&query, 10, None), None).unwrap());
        query.aggregations = vec![Aggregation {
            alias: None,
            function: AggregationFunction::Count { up_to: None },
        }];
        requests.push(run_aggregation_request(db, &aggregation_of(&query), None).unwrap());
    }
    requests
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn an_encoded_id_holds_no_reserved_byte_and_decodes_to_the_id(id in hostile_text(24)) {
        covers!(P: "FS-306", "ARC-004");
        let encoded = encode_id(&id);
        let mut bytes = Vec::new();
        let mut rest = encoded.as_bytes();
        while let Some((&first, tail)) = rest.split_first() {
            if first == b'%' {
                let hex = std::str::from_utf8(&tail[..2]).unwrap();
                prop_assert!(hex.bytes().all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b)));
                bytes.push(u8::from_str_radix(hex, 16).unwrap());
                rest = &tail[2..];
            } else {
                prop_assert!(first.is_ascii_alphanumeric() || b"-._~".contains(&first), "{first}");
                bytes.push(first);
                rest = tail;
            }
        }
        prop_assert_eq!(bytes, id.as_bytes());
    }

    #[test]
    fn every_id_kc_517_allows_is_addressed_as_one_segment(id in hostile_text(24)) {
        covers!(P: "FS-306", "ARC-004");
        prop_assume!(check_id(&id).is_ok());
        let path = CollectionPath::from_segments(vec!["c".to_owned(), id.clone(), "s".to_owned()]).unwrap();
        let built = list_with_missing_request(&emulator(), &path, page_size(50), None).unwrap();
        let segments: Vec<&str> = built.url().path().split('/').collect();
        prop_assert_eq!(segments.len(), 10);
        prop_assert_eq!(segments[8], encode_id(&id));
    }
}

// ----- the requests ----------------------------------------------------------------------------

#[test]
fn each_request_goes_to_its_destination_with_the_class_of_the_connection() {
    covers!("SEC-054", "ARC-093", "FS-009");
    let real = list_collection_ids_request(&google(), None, COLLECTION_PAGE_SIZE, None).unwrap();
    assert_eq!(real.class(), DestinationClass::RealProject);
    assert_eq!(real.url().host_str(), Some("firestore.googleapis.com"));
    assert_eq!(real.method(), Method::Post);
    assert_eq!(body(&real), r#"{"pageSize":100}"#);
    let token = PageToken::new("a&b=c".to_owned());
    let local = list_collection_ids_request(
        &emulator(),
        Some(&document("c/d")),
        page_size(1),
        Some(&token),
    )
    .unwrap();
    assert_eq!(local.class(), DestinationClass::Emulator);
    assert_eq!(
        local.url().as_str(),
        "http://127.0.0.1:8080/v1/projects/demo-project/databases/(default)/documents/c/d:listCollectionIds"
    );
    assert_eq!(body(&local), r#"{"pageSize":1,"pageToken":"a&b=c"}"#);
    // The listing always sends its own page size and `showMissing`, never an order or a time.
    let listed =
        list_with_missing_request(&google(), &collection("c"), page_size(50), Some(&token))
            .unwrap();
    assert_eq!(
        target(&listed),
        "/v1/projects/demo-project/databases/(default)/documents/c?pageSize=50&showMissing=true&pageToken=a%26b%3Dc"
    );
    assert!(listed.body().is_empty());
    for request in [&real, &local] {
        let headers: Vec<&str> = request.headers().iter().map(|h| h.name()).collect();
        assert_eq!(headers, ["content-type"]);
    }
}

#[test]
fn the_database_listing_is_never_built_for_an_emulator() {
    covers!("CON-128", "SEC-054");
    let rig = Rig::new();
    let destination = emulator().destination().clone();
    let error = rig
        .drive(list_databases(&rig.retrier(), &project(), &destination))
        .unwrap_err();
    assert!(matches!(&error, FirestoreError::NotSent(_)));
    assert_eq!(error.error().category(), Category::Unsupported);
    assert_eq!(
        error.error().code().as_str(),
        "firestore.database_list_unsupported"
    );
    assert!(rig.sent().is_empty());
}

#[test]
fn a_database_is_named_only_by_an_id_kc_522_allows_before_it_is_put_in_an_address() {
    covers!("FS-306");
    for good in ["(default)", "other-db", "a2c4"] {
        assert!(FirestoreDatabase::new(&project(), good, Destination::Google).is_ok());
    }
    for bad in ["", "Not_A_Valid_ID", "a/b", "ab", "(other)"] {
        let error = FirestoreDatabase::new(&project(), bad, Destination::Google).unwrap_err();
        assert_eq!(error.code().as_str(), "firestore.database_id_invalid");
    }
}

#[test]
fn every_attribute_of_a_listed_database_is_read_and_an_unknown_value_is_kept_as_not_known() {
    covers!("FS-003");
    let rig = Rig::new();
    rig.answer(200, r#"{"databases":[
        {"name":"projects/demo-project/databases/(default)","type":"FIRESTORE_NATIVE","databaseEdition":"STANDARD","firestoreDataAccessMode":"DATA_ACCESS_MODE_ENABLED","locationId":"nam5","pointInTimeRecoveryEnablement":"POINT_IN_TIME_RECOVERY_DISABLED","concurrencyMode":"OPTIMISTIC"},
        {"name":"projects/demo-project/databases/legacy","type":"DATASTORE_MODE","databaseEdition":"EDITION_FUTURE","firestoreDataAccessMode":"DATA_ACCESS_MODE_UNSPECIFIED"}
    ],"unreachable":[]}"#);
    let listing = rig
        .drive(list_databases(
            &rig.retrier(),
            &project(),
            &Destination::Google,
        ))
        .unwrap();
    let [first, second] = listing.databases.as_slice() else {
        panic!("{listing:?}")
    };
    assert_eq!(first.name.database(), "(default)");
    assert_eq!(first.edition, Attribute::Known(Edition::Standard));
    assert_eq!(first.mode, Attribute::Known(DatabaseMode::FirestoreNative));
    assert_eq!(
        first.firestore_access,
        Attribute::Known(DataAccess::Enabled)
    );
    assert_eq!(
        first.location.as_ref().map(|l| l.as_received()),
        Some("nam5")
    );
    assert_eq!(second.mode, Attribute::Known(DatabaseMode::DatastoreMode));
    assert!(
        matches!(&second.edition, Attribute::NotKnown(text) if text.as_received() == "EDITION_FUTURE")
    );
    assert_eq!(second.firestore_access, Attribute::Unspecified);
    assert_eq!(second.point_in_time_recovery, Attribute::Absent);
    assert_eq!(listing.counts, super::Counts::default());
    let sent = rig.sent();
    assert_eq!(
        sent[0].url().as_str(),
        "https://firestore.googleapis.com/v1/projects/demo-project/databases"
    );
    assert_eq!(sent[0].method(), Method::Get);
}

// ----- listings --------------------------------------------------------------------------------

#[test]
fn a_page_of_collection_ids_gives_their_paths_in_order_its_token_and_one_read() {
    covers!("FS-140", "FS-009");
    let rig = Rig::new();
    rig.answer(
        200,
        r#"{"collectionIds":["b","a","what?"],"nextPageToken":"next"}"#,
    );
    let page = rig
        .drive(list_collection_ids(
            &rig.retrier(),
            &google(),
            Some(&document("c/d")),
            COLLECTION_PAGE_SIZE,
            None,
        ))
        .unwrap();
    let paths: Vec<String> = page
        .collections
        .iter()
        .map(CollectionPath::format)
        .collect();
    assert_eq!(paths, ["c/d/b", "c/d/a", "c/d/what?"]);
    assert_eq!(page.next, Some(PageToken::new("next".to_owned())));
    assert_eq!(page.counts.reads, 1);
    // The last page: no token, and still one read (KC-502).
    rig.answer(200, "{}");
    let page = rig
        .drive(list_collection_ids(
            &rig.retrier(),
            &google(),
            None,
            page_size(1),
            None,
        ))
        .unwrap();
    assert!(page.collections.is_empty() && page.next.is_none());
    assert_eq!(page.counts.reads, 1);
}

#[test]
fn a_path_without_a_document_is_listed_as_missing_and_counted_as_an_estimate() {
    covers!("FS-140", "FS-142", "FS-009");
    let rig = Rig::new();
    rig.answer(
        200,
        &format!(
            r#"{{"documents":[{{"name":"{}"}},{{"name":"{}","fields":{{"x":{{"integerValue":"1"}}}},"createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z"}}],"nextPageToken":"more"}}"#,
            name("c/parent"),
            name("c/real")
        ),
    );
    let page = rig
        .drive(list_with_missing(
            &rig.retrier(),
            &google(),
            &collection("c"),
            page_size(50),
            None,
        ))
        .unwrap();
    assert!(matches!(&page.entries[0], Entry::Missing(path) if path.format() == "c/parent"));
    assert!(
        matches!(&page.entries[1], Entry::Found(doc) if doc.fields.get("x") == Some(&Value::Integer(1)))
    );
    assert_eq!(page.counts.reads, 1);
    assert_eq!(page.counts.estimated_reads, 1);
    assert!(page.next.is_some());
    // A name of another database is not this listing's.
    rig.answer(
        200,
        r#"{"documents":[{"name":"projects/demo-project/databases/other-db/documents/c/x"}]}"#,
    );
    let error = rig
        .drive(list_with_missing(
            &rig.retrier(),
            &google(),
            &collection("c"),
            page_size(50),
            None,
        ))
        .unwrap_err();
    assert_eq!(error.error().code().as_str(), "clients.answer_unexpected");
}

// ----- batchGet --------------------------------------------------------------------------------

#[test]
fn several_missing_documents_were_all_gone_at_the_earliest_time_that_one_was_missed_at() {
    covers!("FS-306", "FS-205");
    let missing = |id: &str, time: Option<&str>| {
        let time = time.map_or_else(String::new, |at| format!(r#","readTime":"{at}""#));
        format!(r#"{{"missing":"{}"{time}}}"#, name(id))
    };
    let first = "2026-12-19T10:00:01Z";
    for (times, missed) in [
        (
            [
                Some("2026-12-19T10:00:03Z"),
                Some(first),
                Some("2026-12-19T10:00:02Z"),
            ],
            Some(first),
        ),
        // One of which nobody says when leaves it open for all.
        ([Some(first), None, Some(first)], None),
    ] {
        let rig = Rig::new();
        let ids = ["c/a", "c/b", "c/d"];
        let all = ids.iter().zip(times).map(|(id, time)| missing(id, time));
        rig.answer(200, &format!("[{}]", all.collect::<Vec<_>>().join(",")));
        let got = rig
            .drive(batch_get(
                &rig.retrier(),
                &google(),
                &ids.map(document),
                None,
            ))
            .unwrap();
        let missed = missed.and_then(|at| Timestamp::parse_rfc3339(at).ok());
        assert_eq!(got.missed_at, missed);
    }
}

#[test]
fn a_batch_read_answers_in_the_order_asked_with_missing_documents_as_missing() {
    covers!("FS-306", "FS-140", "FS-142");
    let rig = Rig::new();
    // In another order than asked, with a string that holds the stream's own punctuation.
    rig.answer(
        200,
        &format!(
            r#"[
  {{"missing":"{}","readTime":"2026-12-19T10:00:01Z"}},
  {{"found":{{"name":"{}","fields":{{"s":{{"stringValue":"],[{{\"x\"}}"}}}},"createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z"}},"readTime":"2026-12-19T10:00:02Z"}}
]"#,
            name("c/gone"),
            name("c/here")
        ),
    );
    let asked = [document("c/here"), document("c/gone"), document("c/here")];
    let got = rig
        .drive(batch_get(&rig.retrier(), &google(), &asked, None))
        .unwrap();
    assert!(
        matches!(&got.entries[0], Entry::Found(doc) if doc.fields.get("s") == Some(&Value::String("],[{\"x\"}".to_owned())))
    );
    assert!(matches!(&got.entries[1], Entry::Missing(path) if path.format() == "c/gone"));
    assert_eq!(got.entries[2], got.entries[0]);
    assert_eq!(got.counts.reads, 1);
    assert_eq!(got.counts.estimated_reads, 1);
    assert_eq!(
        got.read_time,
        Timestamp::parse_rfc3339("2026-12-19T10:00:02Z").ok()
    );
    // Of the missing one alone, which could have been written until the other was read.
    assert_eq!(
        got.missed_at,
        Timestamp::parse_rfc3339("2026-12-19T10:00:01Z").ok()
    );
    // A name asked twice is sent once (KC-494).
    assert_eq!(
        body(&rig.sent()[0]),
        format!(
            r#"{{"documents":["{}","{}"]}}"#,
            name("c/here"),
            name("c/gone")
        )
    );
    // Nothing to read, nothing sent.
    assert!(
        rig.drive(batch_get(&rig.retrier(), &google(), &[], None))
            .unwrap()
            .entries
            .is_empty()
    );
    assert_eq!(rig.sent().len(), 1);
}

#[test]
fn a_batch_answer_that_leaves_out_a_name_or_names_another_is_refused() {
    covers!("FS-306", "SEC-061");
    let rig = Rig::new();
    for answer in [
        "[]".to_owned(),
        format!(r#"[{{"missing":"{}"}}]"#, name("c/other")),
        format!(
            r#"[{{"missing":"{}"}},{{"missing":"{}"}}]"#,
            name("c/a"),
            name("c/a")
        ),
        format!(r#"[{{"missing":"{}"}}"#, name("c/a")),
        // A message both found and missing, or either twice, is no message of the API (KC-494).
        format!(
            r#"[{{"found":{{"name":"{a}","createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z"}},"missing":"{a}"}}]"#,
            a = name("c/a")
        ),
        format!(r#"[{{"missing":"{a}","missing":"{a}"}}]"#, a = name("c/a")),
        format!(
            r#"[{{"found":{{"name":"{a}"}},"found":{{"name":"{a}"}}}}]"#,
            a = name("c/a")
        ),
        r#"{"missing":1}"#.to_owned(),
    ] {
        rig.answer(200, &answer);
        let error = rig
            .drive(batch_get(
                &rig.retrier(),
                &google(),
                &[document("c/a")],
                None,
            ))
            .unwrap_err();
        assert!(matches!(error, FirestoreError::Unreadable(_)), "{answer}");
        assert_eq!(error.error().category(), Category::Internal);
    }
    // A value refused deep in an entry names the entry and the place, apart from the error.
    rig.answer(
        200,
        &format!(
            r#"[{{"found":{{"name":"{}","fields":{{"secret-field":{{"bogus":1}}}}}}}}]"#,
            name("c/a")
        ),
    );
    let FirestoreError::Unreadable(unreadable) = rig
        .drive(batch_get(
            &rig.retrier(),
            &google(),
            &[document("c/a")],
            None,
        ))
        .unwrap_err()
    else {
        panic!()
    };
    assert_eq!(
        unreadable.place(),
        [
            PlaceStep::Entry(0),
            PlaceStep::Field("secret-field".to_owned())
        ]
    );
    assert!(!format!("{unreadable:?}").contains("secret"));
}

#[test]
fn only_a_document_asked_for_by_its_full_name_counts_as_one_that_arrived() {
    covers!("FS-306", "SEC-061");
    let bad = r#""fields":{"f":{"bogus":1}}"#;
    let (a, other) = (name("c/a"), name("c/other"));
    let elsewhere = "projects/demo-project/databases/other-db/documents/c/a";
    let deep = format!("{}{}", "[".repeat(1_000), "]".repeat(1_000));
    let good = r#""createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z""#;
    for (answer, arrived) in [
        (format!(r#"[{{"found":{{"name":"{a}",{bad}}}}}]"#), true),
        // Wherever its name stands in it.
        (format!(r#"[{{"found":{{{bad},"name":"{a}"}}}}]"#), true),
        (
            format!(r#"[{{"found":{{"name":"{a}","updateTime":7}}}}]"#),
            true,
        ),
        (
            format!(r#"[{{"found":{{"name":"{other}",{bad}}}}}]"#),
            false,
        ),
        (
            format!(r#"[{{"found":{{"name":"{elsewhere}",{bad}}}}}]"#),
            false,
        ),
        (format!(r#"[{{"found":{{"name":"c/a",{bad}}}}}]"#), false),
        (format!(r#"[{{"found":{{{bad}}}}}]"#), false),
        (String::from(r#"[{"found":"text"}]"#), false),
        (String::from(r#"[{"found":{"name":7}}]"#), false),
        (format!(r#"[{{"found":{deep}}}]"#), false),
        (
            format!(r#"[{{"found":{{"name":"{a}","fields":{deep}}}}}]"#),
            false,
        ),
        // Already answered, or missing as well: the answer is wrong, not the document.
        (
            format!(r#"[{{"found":{{"name":"{a}",{good}}}}},{{"found":{{"name":"{a}",{bad}}}}}]"#),
            false,
        ),
        (
            format!(r#"[{{"found":{{"name":"{a}",{bad}}},"missing":"{a}"}}]"#),
            false,
        ),
    ] {
        let rig = Rig::new();
        rig.answer(200, &answer);
        let error = rig
            .drive(batch_get(
                &rig.retrier(),
                &google(),
                &[document("c/a")],
                None,
            ))
            .unwrap_err();
        assert_eq!(error.error().code().as_str(), "clients.answer_unexpected");
        let FirestoreError::Unreadable(unreadable) = &error else {
            panic!("{error:?}")
        };
        let short = answer.get(..60).unwrap_or(&answer);
        assert_eq!(unreadable.is_of_document(), arrived, "{short}");
    }
}

#[test]
fn a_read_past_time_is_sent_in_the_body() {
    covers!("FS-011");
    let time = Timestamp::parse_rfc3339("2026-12-19T10:00:00.5Z").unwrap();
    let built = batch_get_request(&emulator(), &[document("c/d")], Some(time)).unwrap();
    assert_eq!(
        body(&built),
        format!(
            r#"{{"documents":["{}"],"readTime":"2026-12-19T10:00:00.500000Z"}}"#,
            name("c/d")
        )
    );
    assert_eq!(built.url().query(), None);
}

// ----- commit ----------------------------------------------------------------------------------

fn time(text: &str) -> Timestamp {
    Timestamp::parse_rfc3339(text).unwrap()
}

fn edit(precondition: Precondition) -> Write {
    let mut fields = Map::new();
    fields.insert("x", Value::Integer(1));
    Write::Update {
        path: document("c/d"),
        fields,
        mask: Some(vec![
            FieldPath::of("x").unwrap(),
            FieldPath::new(vec!["a.b".to_owned(), "c".to_owned()]).unwrap(),
        ]),
        precondition,
    }
}

#[test]
fn a_commit_carries_each_precondition_in_its_body_and_the_mask_as_field_paths() {
    covers!("QA-062", "FS-306");
    let writes = [
        edit(Precondition::UpdateTime(time(
            "2026-12-19T10:00:00.123456Z",
        ))),
        Write::Update {
            path: document("c/new"),
            fields: Map::new(),
            mask: None,
            precondition: Precondition::Missing,
        },
        Write::Delete {
            path: document("c/old"),
            precondition: Precondition::Exists,
        },
        Write::Delete {
            path: document("c/any"),
            precondition: Precondition::None,
        },
    ];
    let built = commit_request(&google(), &writes).unwrap();
    assert_eq!(
        built.url().path(),
        "/v1/projects/demo-project/databases/(default)/documents:commit"
    );
    assert_eq!(built.url().query(), None);
    assert_eq!(
        body(&built),
        format!(
            concat!(
                r#"{{"writes":[{{"update":{{"name":"{}","fields":{{"x":{{"integerValue":"1"}}}}}},"updateMask":{{"fieldPaths":["x","`a.b`.c"]}},"currentDocument":{{"updateTime":"2026-12-19T10:00:00.123456Z"}}}},"#,
                r#"{{"update":{{"name":"{}","fields":{{}}}},"currentDocument":{{"exists":false}}}},"#,
                r#"{{"delete":"{}","currentDocument":{{"exists":true}}}},"#,
                r#"{{"delete":"{}"}}]}}"#
            ),
            name("c/d"),
            name("c/new"),
            name("c/old"),
            name("c/any")
        )
    );
    // A name in a body is sent as it is, never percent-encoded (FS-306).
    let reserved = "c/plus+sign %25?#";
    let built = commit_request(
        &google(),
        &[Write::Delete {
            path: document(reserved),
            precondition: Precondition::None,
        }],
    )
    .unwrap();
    assert_eq!(
        body(&built),
        format!(r#"{{"writes":[{{"delete":"{}"}}]}}"#, name(reserved))
    );
}

#[test]
fn the_idempotence_of_a_commit_follows_the_writes_it_sends() {
    covers!("ARC-053");
    let retried = [
        edit(Precondition::UpdateTime(time("2026-12-19T10:00:00Z"))),
        Write::Update {
            path: document("c/n"),
            fields: Map::new(),
            mask: None,
            precondition: Precondition::Missing,
        },
        Write::Delete {
            path: document("c/o"),
            precondition: Precondition::UpdateTime(time("2026-12-19T10:00:00Z")),
        },
    ];
    assert_eq!(
        commit_idempotence(&write_shapes(&retried)),
        Idempotence::Idempotent
    );
    for never in [Precondition::Exists, Precondition::None] {
        let mut writes = retried.to_vec();
        writes.push(Write::Delete {
            path: document("c/p"),
            precondition: never,
        });
        assert_eq!(
            commit_idempotence(&write_shapes(&writes)),
            Idempotence::NotIdempotent
        );
    }
}

#[test]
fn an_applied_commit_gives_its_times_and_counts_writes_and_deletes() {
    covers!("FS-141");
    let rig = Rig::new();
    rig.answer(200, r#"{"writeResults":[{"updateTime":"2026-12-19T10:00:01Z"},{}],"commitTime":"2026-12-19T10:00:01Z"}"#);
    let writes = [
        edit(Precondition::UpdateTime(time("2026-12-19T10:00:00Z"))),
        Write::Delete {
            path: document("c/old"),
            precondition: Precondition::UpdateTime(time("2026-12-19T10:00:00Z")),
        },
    ];
    let CommitOutcome::Applied(committed) =
        rig.drive(commit(&rig.retrier(), &google(), &writes, rig.start_by()))
    else {
        panic!()
    };
    assert_eq!(committed.commit_time, time("2026-12-19T10:00:01Z"));
    assert_eq!(
        committed.update_times,
        vec![Some(time("2026-12-19T10:00:01Z")), None]
    );
    assert_eq!((committed.counts.writes, committed.counts.deletes), (1, 1));
    // An answer with a result missing is not taken as applied: it is settled by reading.
    rig.answer(
        200,
        r#"{"writeResults":[{}],"commitTime":"2026-12-19T10:00:01Z"}"#,
    );
    let outcome = rig.drive(commit(&rig.retrier(), &google(), &writes, rig.start_by()));
    assert!(matches!(
        outcome,
        CommitOutcome::Unknown(FirestoreError::Unreadable(_), _)
    ));
    assert_eq!(outcome.counts().unknown, 2);
}

#[test]
fn a_refused_commit_is_not_applied_and_its_writes_are_counted_as_failed() {
    covers!("FS-141", "ARC-051");
    let rig = Rig::new();
    rig.answer(400, r#"{"error":{"code":400,"message":"the stored version does not match","status":"FAILED_PRECONDITION"}}"#);
    let outcome = rig.drive(commit(
        &rig.retrier(),
        &google(),
        &[edit(Precondition::UpdateTime(time("2026-12-19T10:00:00Z")))],
        rig.start_by(),
    ));
    let CommitOutcome::NotApplied(error, counts) = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(
        error.refusal().map(|r| r.kind()),
        Some(RefusalKind::PreconditionFailed)
    );
    assert_eq!(error.error().category(), Category::Conflict);
    assert_eq!(counts.failed, 1);
    assert_eq!(counts.writes, 0);
    assert_eq!(rig.sent().len(), 1, "a refusal is not retried");
}

#[test]
fn a_write_that_must_exist_is_sent_once_and_its_lost_answer_leaves_the_outcome_unknown() {
    covers!("ARC-053");
    let rig = Rig::new();
    rig.lose_answer();
    rig.answer(
        200,
        r#"{"writeResults":[{}],"commitTime":"2026-12-19T10:00:01Z"}"#,
    );
    let outcome = rig.drive(commit(
        &rig.retrier(),
        &google(),
        &[edit(Precondition::Exists)],
        rig.start_by(),
    ));
    assert!(
        matches!(&outcome, CommitOutcome::Unknown(FirestoreError::Failed(f), _) if f.attempts() == 1)
    );
    assert_eq!(outcome.counts().unknown, 1);
    assert_eq!(rig.sent().len(), 1, "never retried");
}

#[test]
fn a_commit_answered_as_a_success_whose_body_breaks_off_midway_leaves_the_outcome_unknown() {
    covers!("ARC-052", "ARC-053");
    let clock = FakeClock::default();
    let http = Scripted::new(
        &clock,
        [Step::Pieces(
            200,
            Vec::new(),
            vec![
                Piece::text(r#"{"writeResults":[{"updateTime":"2026-12-19T10:00:01Z"}],"#),
                Piece::Wait(std::time::Duration::from_secs(1)),
                Piece::Break,
            ],
        )],
    );
    let random = FakeRandom::with_seed(5);
    let progress = |_: &RetryWait| {};
    let cancelled = || false;
    let runner = retrier(&http, &clock, &random, 5, &progress, &cancelled);
    let start_by = clock
        .monotonic()
        .saturating_add(std::time::Duration::from_secs(30));
    let outcome = run_advancing(
        &clock,
        commit(&runner, &google(), &[edit(Precondition::Exists)], start_by),
    );
    let CommitOutcome::Unknown(error, counts) = outcome else {
        panic!("{outcome:?}")
    };
    let failure = error.failure().unwrap();
    assert!(failure.outcome_unknown());
    assert_eq!(failure.attempts(), 1);
    assert_eq!(counts.unknown, 1);
    assert_eq!((counts.writes, counts.failed), (0, 0));
    assert_eq!(http.sent().len(), 1);
}

#[test]
fn a_retried_write_refused_at_the_retry_is_reported_as_unknown_and_never_as_failed() {
    covers!("ARC-053", "ARC-052");
    for (precondition, refusal) in [
        (
            Precondition::UpdateTime(time("2026-12-19T10:00:00Z")),
            r#"{"error":{"code":400,"message":"the stored version does not match","status":"FAILED_PRECONDITION"}}"#,
        ),
        (
            Precondition::Missing,
            r#"{"error":{"code":409,"message":"entity already exists","status":"ALREADY_EXISTS"}}"#,
        ),
    ] {
        let rig = Rig::new();
        rig.lose_answer();
        let status = if precondition == Precondition::Missing {
            409
        } else {
            400
        };
        rig.answer(status, refusal);
        let outcome = rig.drive(commit(
            &rig.retrier(),
            &emulator(),
            &[edit(precondition)],
            rig.start_by(),
        ));
        let CommitOutcome::Unknown(error, counts) = outcome else {
            panic!("{outcome:?}")
        };
        let failure = error.failure().unwrap();
        assert_eq!(failure.attempts(), 2);
        assert!(failure.outcome_unknown());
        assert_eq!(error.error().category(), Category::Conflict);
        assert_eq!(counts.unknown, 1);
        assert_eq!(counts.failed, 0);
    }
}

/// Every form of every error the client returns, and the Debug form of what it reads: none holds
/// a project, database, collection, document or field name, a value, a token, a time or a
/// server's message (SEC-091). Each is made recognisable here so that a leak would show.
#[test]
fn every_error_and_debug_form_holds_no_name_or_value() {
    covers!("SEC-091");
    let secrets = [
        "demo-project",
        "secret-db",
        "secret-col",
        "secret-doc",
        "secret-field",
        "secret-value",
        "secret-token",
        "secret-message",
        "2026",
    ];
    let project = crate::request::ProjectId::parse("demo-project").unwrap();
    let database = FirestoreDatabase::new(&project, "secret-db", Destination::Google).unwrap();
    let full = |path: &str| format!("projects/demo-project/databases/secret-db/documents/{path}");
    let mut shown = Vec::new();
    let show_error = |shown: &mut Vec<String>, error: &FirestoreError| {
        let inner = error.error();
        shown.push(format!("{error:?}"));
        shown.push(format!("{inner}"));
        shown.push(format!("{inner:?}"));
        for fact in inner.facts() {
            shown.push(format!("{fact:?}"));
        }
    };
    let collection = collection("secret-col");
    let asked = [document("secret-col/secret-doc")];
    // Answers that break a rule, deep in a value, in a name, in a time, beyond a limit; a
    // refusal with a message; an error inside the stream; a commit refused and one unknown.
    let batch_answers = [
        format!(
            r#"[{{"found":{{"name":"{}","fields":{{"secret-field":{{"stringValue":"secret-value","x":1}}}}}}}}]"#,
            full("secret-col/secret-doc")
        ),
        format!(r#"[{{"missing":"{}"}}]"#, full("secret-col/secret-other")),
        format!(
            r#"[{{"missing":"{}","readTime":"2026-secret-value"}}]"#,
            full("secret-col/secret-doc")
        ),
        format!(
            r#"[{{"missing":"{}"}},{{"error":{{"code":503,"message":"secret-message secret-col","status":"UNAVAILABLE"}}}}]"#,
            full("secret-col/secret-doc")
        ),
        r#"[{"secret-field": secret-value}]"#.to_owned(),
    ];
    for answer in &batch_answers {
        let rig = Rig::new();
        rig.answer(200, answer);
        let error = rig
            .drive(batch_get(&rig.retrier(), &database, &asked, None))
            .unwrap_err();
        show_error(&mut shown, &error);
    }
    let rig = Rig::new();
    rig.answer(
        403,
        r#"{"error":{"code":403,"message":"secret-message on secret-db","status":"PERMISSION_DENIED"}}"#,
    );
    show_error(
        &mut shown,
        &rig.drive(batch_get(&rig.retrier(), &database, &asked, None))
            .unwrap_err(),
    );
    for answer in [
        format!(
            r#"{{"documents":[{{"name":"{}"}}]}}"#,
            full("elsewhere/secret-doc")
        ),
        r#"{"documents":[],"nextPageToken":7}"#.to_owned(),
        r#"{"documents":[{"createTime":"secret-value"}]}"#.to_owned(),
    ] {
        let rig = Rig::new();
        rig.answer(200, &answer);
        let error = rig
            .drive(list_documents(
                &rig.retrier(),
                &database,
                &collection,
                page_size(10),
                Some(&PageToken::new("secret-token".to_owned())),
            ))
            .unwrap_err();
        show_error(&mut shown, &error);
    }
    let write = Write::Update {
        path: document("secret-col/secret-doc"),
        fields: std::iter::once((
            "secret-field".to_owned(),
            Value::String("secret-value".to_owned()),
        ))
        .collect(),
        mask: None,
        precondition: Precondition::UpdateTime(time("2026-12-19T10:00:00Z")),
    };
    for (status, answer) in [
        (
            400,
            r#"{"error":{"code":400,"message":"secret-message","status":"FAILED_PRECONDITION"}}"#,
        ),
        (
            200,
            r#"{"writeResults":[{"updateTime":"secret-value"}],"commitTime":"2026-12-19T10:00:01Z"}"#,
        ),
    ] {
        let rig = Rig::new();
        rig.answer(status, answer);
        let outcome = rig.drive(commit(
            &rig.retrier(),
            &database,
            std::slice::from_ref(&write),
            rig.start_by(),
        ));
        shown.push(format!("{outcome:?}"));
        match &outcome {
            CommitOutcome::NotApplied(error, _) | CommitOutcome::Unknown(error, _) => {
                show_error(&mut shown, error);
            }
            CommitOutcome::Applied(_) => panic!("{outcome:?}"),
        }
    }
    // What the client reads, and what it is given.
    let rig = Rig::new();
    rig.answer(
        200,
        &format!(
            r#"[{{"found":{{"name":"{}","fields":{{"secret-field":{{"stringValue":"secret-value"}}}},"createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z"}},"readTime":"2026-12-19T10:00:01Z"}}]"#,
            full("secret-col/secret-doc")
        ),
    );
    let got = rig
        .drive(batch_get(&rig.retrier(), &database, &asked, None))
        .unwrap();
    shown.push(format!("{got:?}"));
    shown.push(format!(
        "{write:?} {database:?} {:?}",
        PageToken::new("secret-token".to_owned())
    ));
    assert!(shown.len() > 30, "{}", shown.len());
    for text in &shown {
        for secret in secrets {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
}

// ----- the oneof of a batch message, an error inside a stream, unknown members -----------------

#[test]
fn a_batch_message_both_found_and_missing_is_refused_at_its_entry() {
    covers!("FS-306", "SEC-061");
    let rig = Rig::new();
    rig.answer(
        200,
        &format!(
            r#"[{{"missing":"{b}"}},{{"found":{{"name":"{a}","createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z"}},"missing":"{a}","readTime":"2026-12-19T10:00:01Z"}}]"#,
            a = name("c/a"),
            b = name("c/b")
        ),
    );
    let error = rig
        .drive(batch_get(
            &rig.retrier(),
            &google(),
            &[document("c/a"), document("c/b")],
            None,
        ))
        .unwrap_err();
    let FirestoreError::Unreadable(unreadable) = &error else {
        panic!("{error:?}")
    };
    assert_eq!(unreadable.place(), [PlaceStep::Entry(1)]);
    assert_eq!(
        unreadable.error().fact("rule").map(|rule| rule.to_string()),
        Some("message_invalid".to_owned())
    );
    // Either twice is refused where it stands, as JSON with a repeated name.
    rig.answer(
        200,
        &format!(r#"[{{"missing":"{a}","missing":"{a}"}}]"#, a = name("c/a")),
    );
    let error = rig
        .drive(batch_get(
            &rig.retrier(),
            &google(),
            &[document("c/a")],
            None,
        ))
        .unwrap_err();
    let FirestoreError::Unreadable(unreadable) = &error else {
        panic!("{error:?}")
    };
    assert_eq!(unreadable.place(), [PlaceStep::Entry(0)]);
    assert!(unreadable.error().fact("line").is_some());
}

#[test]
fn an_error_inside_a_batch_answer_is_read_by_its_status_with_what_arrived_before_it() {
    covers!("ARC-051", "FS-140");
    let rig = Rig::new();
    rig.answer(
        200,
        &format!(
            r#"[{{"missing":"{}","readTime":"2026-12-19T10:00:01Z"}},{{"error":{{"code":503,"message":"x","status":"UNAVAILABLE"}}}}]"#,
            name("c/a")
        ),
    );
    rig.answer(200, "[]");
    let error = rig
        .drive(batch_get(
            &rig.retrier(),
            &google(),
            &[document("c/a"), document("c/b")],
            None,
        ))
        .unwrap_err();
    let FirestoreError::StreamEnded(ended) = &error else {
        panic!("{error:?}")
    };
    assert_eq!(ended.refusal.kind(), RefusalKind::ServerFailed);
    assert_eq!(error.error().category(), Category::Network);
    assert_eq!(error.error().code().as_str(), "google.unavailable");
    assert!(matches!(&ended.received[..], [Entry::Missing(path)] if path.format() == "c/a"));
    assert_eq!(ended.counts.estimated_reads, 1);
    // A body was handed on before the error: it is not read twice.
    assert_eq!(rig.sent().len(), 1);
}

#[test]
fn a_member_the_api_may_add_later_is_passed_over_in_every_answer() {
    covers!("SEC-061");
    let rig = Rig::new();
    // A batch message and its document.
    rig.answer(
        200,
        &format!(
            r#"[{{"found":{{"name":"{}","later":{{"a":[1]}},"fields":{{"x":{{"integerValue":"1"}}}}}},"transaction":"dA==","later":true}}]"#,
            name("c/a")
        ),
    );
    let got = rig
        .drive(batch_get(
            &rig.retrier(),
            &google(),
            &[document("c/a")],
            None,
        ))
        .unwrap();
    assert!(
        matches!(&got.entries[0], Entry::Found(doc) if doc.fields.get("x") == Some(&Value::Integer(1)))
    );
    // A listing page and its entries, of each listing.
    for missing in [false, true] {
        rig.answer(
            200,
            &format!(
                r#"{{"documents":[{{"name":"{}","later":1,"updateTime":"2026-12-19T10:00:00Z"}}],"later":{{"b":2}}}}"#,
                name("c/a")
            ),
        );
        let page = if missing {
            rig.drive(list_with_missing(
                &rig.retrier(),
                &google(),
                &collection("c"),
                page_size(10),
                None,
            ))
        } else {
            rig.drive(list_documents(
                &rig.retrier(),
                &google(),
                &collection("c"),
                page_size(10),
                None,
            ))
        }
        .unwrap();
        assert!(matches!(&page.entries[..], [Entry::Found(_)]));
    }
    // A write result and the commit's answer.
    rig.answer(
        200,
        r#"{"writeResults":[{"updateTime":"2026-12-19T10:00:01Z","transformResults":[],"later":1}],"commitTime":"2026-12-19T10:00:01Z","later":{}}"#,
    );
    let outcome = rig.drive(commit(
        &rig.retrier(),
        &google(),
        &[edit(Precondition::Exists)],
        rig.start_by(),
    ));
    assert!(matches!(outcome, CommitOutcome::Applied(_)), "{outcome:?}");
    // A value stays strict: a document that holds a member it does not know is not read. It is
    // counted, and hides no other.
    rig.answer(
        200,
        &format!(
            r#"{{"documents":[{{"name":"{}","fields":{{"x":{{"integerValue":"1","later":1}}}}}},{{"name":"{}","fields":{{}}}}]}}"#,
            name("c/a"),
            name("c/b")
        ),
    );
    let page = rig
        .drive(list_documents(
            &rig.retrier(),
            &google(),
            &collection("c"),
            page_size(10),
            None,
        ))
        .unwrap();
    assert!(matches!(&page.entries[..], [Entry::Found(_)]));
    assert_eq!((page.unread, page.counts.reads), (1, 2));
}

/// Only a document that names itself, in the collection asked, is counted in place of being given;
/// any other refuses the page whole, and what arrived is counted for the meter.
#[test]
fn a_document_of_a_listing_that_cannot_be_read_is_counted_only_where_it_belongs() {
    covers!("SEC-061", "FS-306", "FS-140");
    let odd = |name: &str| format!(r#"{{"name":{name},"fields":{{"x":{{"later":"secret"}}}}}}"#);
    let good = |path: &str| format!(r#"{{"name":"{}","fields":{{}}}}"#, name(path));
    let quoted = |path: &str| format!("\"{}\"", name(path));
    let list = |documents: &[String]| {
        let rig = Rig::new();
        rig.answer(
            200,
            &format!(
                r#"{{"documents":[{}],"nextPageToken":"more"}}"#,
                documents.join(",")
            ),
        );
        rig.drive(list_documents(
            &rig.retrier(),
            &google(),
            &collection("c"),
            page_size(10),
            None,
        ))
    };
    for at in 0..3 {
        let mut documents = vec![good("c/a"), good("c/b"), good("c/c")];
        documents[at] = odd(&quoted(["c/a", "c/b", "c/c"][at]));
        let page = list(&documents).unwrap();
        let paths: Vec<String> = page.entries.iter().map(|it| it.path().format()).collect();
        let mut expected = vec!["c/a", "c/b", "c/c"];
        expected.remove(at);
        assert_eq!(paths, expected);
        assert_eq!((page.unread, page.counts.reads), (1, 3));
        // The next page is the token's, whichever document was the last.
        assert!(page.next.is_some());
    }
    for strange in [
        odd(&quoted("other/a")),
        odd(&quoted("c/a/c/b")),
        odd("7"),
        odd("\"projects/demo-project/databases/other/documents/c/a\""),
        r#"{"fields":{"x":{"later":"secret"}}}"#.to_owned(),
    ] {
        let error = list(&[good("c/a"), strange.clone()]).unwrap_err();
        let FirestoreError::Unreadable(unreadable) = &error else {
            panic!("{strange}: {error:?}")
        };
        assert_eq!(unreadable.place().first(), Some(&PlaceStep::Entry(1)));
        assert_eq!(error.counts().reads, 2);
        assert!(!format!("{error:?}").contains("secret"));
    }
}

// ----- the listing of documents ----------------------------------------------------------------

#[test]
fn a_page_of_documents_is_asked_with_its_size_and_token_and_no_read_time() {
    covers!("FS-009", "FS-011");
    let token = PageToken::new("next+/=".to_owned());
    let built = list_documents_request(
        &google(),
        &collection("u/a/c"),
        page_size(300),
        Some(&token),
    )
    .unwrap();
    assert_eq!(built.method(), Method::Get);
    assert_eq!(
        target(&built),
        "/v1/projects/demo-project/databases/(default)/documents/u/a/c?pageSize=300&pageToken=next%2B%2F%3D"
    );
    assert!(built.body().is_empty());
    let first = list_documents_request(&google(), &collection("c"), page_size(10), None).unwrap();
    assert_eq!(first.url().query(), Some("pageSize=10"));
}

#[test]
fn a_page_of_documents_gives_each_document_and_counts_one_read_each() {
    covers!("FS-009", "FS-140");
    let rig = Rig::new();
    rig.answer(
        200,
        &format!(
            r#"{{"documents":[{{"name":"{}","fields":{{"x":{{"integerValue":"1"}}}},"createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z"}},{{"name":"{}"}}],"nextPageToken":"more"}}"#,
            name("c/a"),
            name("c/b")
        ),
    );
    let page = rig
        .drive(list_documents(
            &rig.retrier(),
            &google(),
            &collection("c"),
            page_size(10),
            None,
        ))
        .unwrap();
    // Without showMissing every entry is a document, an empty one included.
    assert!(
        page.entries
            .iter()
            .all(|entry| matches!(entry, Entry::Found(_)))
    );
    assert_eq!(page.counts.reads, 2);
    assert_eq!(page.counts.estimated_reads, 0);
    assert_eq!(page.next, Some(PageToken::new("more".to_owned())));
    rig.answer(200, "{}");
    let page = rig
        .drive(list_documents(
            &rig.retrier(),
            &google(),
            &collection("c"),
            page_size(10),
            None,
        ))
        .unwrap();
    assert!(page.entries.is_empty() && page.next.is_none());
    assert!(target(&rig.sent()[0]).ends_with("/documents/c?pageSize=10"));
}

#[test]
fn a_listing_that_names_a_document_outside_the_collection_asked_is_refused_whole() {
    covers!("FS-306");
    for (entry, place) in [
        // Another collection, a subcollection below the one asked, its parent's document.
        (name("elsewhere/x"), 1),
        (name("c/a/sub/x"), 1),
        // Another database.
        (
            "projects/demo-project/databases/other-db/documents/c/x".to_owned(),
            1,
        ),
    ] {
        for missing in [false, true] {
            let rig = Rig::new();
            rig.answer(
                200,
                &format!(
                    r#"{{"documents":[{{"name":"{}"}},{{"name":"{entry}"}}]}}"#,
                    name("c/a")
                ),
            );
            let result = if missing {
                rig.drive(list_with_missing(
                    &rig.retrier(),
                    &google(),
                    &collection("c"),
                    page_size(10),
                    None,
                ))
            } else {
                rig.drive(list_documents(
                    &rig.retrier(),
                    &google(),
                    &collection("c"),
                    page_size(10),
                    None,
                ))
            };
            let error = result.unwrap_err();
            let FirestoreError::Unreadable(unreadable) = &error else {
                panic!("{error:?}")
            };
            assert_eq!(error.error().code().as_str(), "clients.answer_unexpected");
            assert_eq!(unreadable.place().first(), Some(&PlaceStep::Entry(place)));
        }
    }
    // A batch answer naming a document of another database is refused as well.
    let rig = Rig::new();
    rig.answer(
        200,
        r#"[{"missing":"projects/demo-project/databases/other-db/documents/c/a"}]"#,
    );
    let error = rig
        .drive(batch_get(
            &rig.retrier(),
            &google(),
            &[document("c/a")],
            None,
        ))
        .unwrap_err();
    assert_eq!(error.error().code().as_str(), "clients.answer_unexpected");
}

// ----- the bounds of SEC-061 -------------------------------------------------------------------

/// `body` padded with spaces to `length` bytes.
fn padded(body: &str, length: usize) -> String {
    format!("{body}{}", " ".repeat(length - body.len()))
}

#[test]
fn a_collection_listing_and_a_commit_answer_are_read_to_one_mebibyte_and_no_more() {
    covers!("SEC-061");
    assert_eq!(
        (LISTING_ANSWER_LIMIT, COMMIT_ANSWER_LIMIT),
        (1_048_576, 1_048_576)
    );
    let ids = r#"{"collectionIds":["a"]}"#;
    for (length, read) in [
        (LISTING_ANSWER_LIMIT, true),
        (LISTING_ANSWER_LIMIT + 1, false),
    ] {
        let rig = Rig::new();
        rig.answer(200, &padded(ids, length));
        let result = rig.drive(list_collection_ids(
            &rig.retrier(),
            &google(),
            None,
            page_size(10),
            None,
        ));
        assert_eq!(result.is_ok(), read, "{length}");
        if let Err(error) = result {
            assert_eq!(error.error().code().as_str(), "http.body_too_large");
        }
    }
    // A commit answered as a success beyond its limit may have been applied: unknown.
    let applied = r#"{"writeResults":[{}],"commitTime":"2026-12-19T10:00:01Z"}"#;
    for (length, read) in [
        (COMMIT_ANSWER_LIMIT, true),
        (COMMIT_ANSWER_LIMIT + 1, false),
    ] {
        let rig = Rig::new();
        rig.answer(200, &padded(applied, length));
        let outcome = rig.drive(commit(
            &rig.retrier(),
            &google(),
            &[edit(Precondition::Exists)],
            rig.start_by(),
        ));
        if read {
            assert!(matches!(outcome, CommitOutcome::Applied(_)), "{outcome:?}");
        } else {
            let CommitOutcome::Unknown(error, _) = &outcome else {
                panic!("{outcome:?}")
            };
            assert_eq!(error.error().code().as_str(), "http.body_too_large");
        }
    }
}

#[test]
fn a_document_answer_is_refused_once_it_passes_its_limit_or_announces_more() {
    covers!("SEC-061");
    assert_eq!(super::DOCUMENTS_ANSWER_LIMIT, 67_108_864);
    // The 64 MiB of a batch answer and of a listing page, lowered for the test: a stand-in that
    // repeats a small message passes it.
    let message = format!(r#"{{"missing":"{}"}}"#, name("c/a"));
    let paths: Vec<DocumentPath> = (0..50).map(|n| document(&format!("c/d{n}"))).collect();
    let answer = format!(
        "[{}]",
        paths
            .iter()
            .map(|path| format!(r#"{{"missing":"{}"}}"#, name(&path.format())))
            .collect::<Vec<_>>()
            .join(",")
    );
    let rig = Rig::new();
    rig.answer(200, &answer);
    let error = rig
        .drive(super::batch_get::batch_get_within(
            &rig.retrier(),
            &google(),
            &paths,
            None,
            10 * message.len(),
            &super::ReadWatch::new(),
        ))
        .unwrap_err();
    assert_eq!(error.error().code().as_str(), "http.body_too_large");
    let rig = Rig::new();
    rig.answer(
        200,
        &format!(r#"{{"documents":[],"later":"{}"}}"#, "x".repeat(4096)),
    );
    let built = list_documents_request(&google(), &collection("c"), page_size(10), None).unwrap();
    let error = rig
        .drive(super::listing::read_listing(
            &rig.retrier(),
            built,
            4096,
            &super::ReadWatch::new(),
        ))
        .unwrap_err();
    assert_eq!(error.error().code().as_str(), "http.body_too_large");
    // A length announced beyond the limit is refused before the body is read.
    let rig = Rig::new();
    rig.http.respond(
        firecraft_ports::fakes::ScriptedResponse::new(200)
            .with_header(
                "content-length",
                (super::DOCUMENTS_ANSWER_LIMIT + 1).to_string(),
            )
            .unwrap()
            .with_chunk(b"{}".to_vec()),
    );
    let error = rig
        .drive(list_documents(
            &rig.retrier(),
            &google(),
            &collection("c"),
            page_size(10),
            None,
        ))
        .unwrap_err();
    assert_eq!(error.error().code().as_str(), "http.body_too_large");
}

#[test]
fn a_listing_page_is_read_to_two_hundred_levels_of_json_and_no_deeper() {
    covers!("SEC-061");
    // The page is the first level; 199 arrays in a member it does not know make 200.
    for (arrays, read) in [(199, true), (200, false)] {
        let rig = Rig::new();
        rig.answer(
            200,
            &format!(
                r#"{{"later":{}{}}}"#,
                "[".repeat(arrays),
                "]".repeat(arrays)
            ),
        );
        let result = rig.drive(list_documents(
            &rig.retrier(),
            &google(),
            &collection("c"),
            page_size(10),
            None,
        ));
        assert_eq!(result.is_ok(), read, "{arrays}");
    }
}

// ----- reads whose body breaks off --------------------------------------------------------------

/// Runs `call` with a runner of `attempts` attempts over the scripted `steps`; its output, and
/// how many requests were sent.
fn scripted<T>(
    steps: Vec<Step>,
    attempts: u8,
    call: impl AsyncFnOnce(&crate::retry::Retrier<'_>) -> T,
) -> (T, usize) {
    let clock = FakeClock::default();
    let http = Scripted::new(&clock, steps);
    let random = FakeRandom::with_seed(5);
    let progress = |_: &RetryWait| {};
    let cancelled = || false;
    let runner = retrier(&http, &clock, &random, attempts, &progress, &cancelled);
    let output = run_advancing(&clock, call(&runner));
    (output, http.sent().len())
}

/// A success whose body is `text` and then breaks off.
fn broken_after(text: &str) -> Step {
    Step::Pieces(200, Vec::new(), vec![Piece::text(text), Piece::Break])
}

fn whole(text: &str) -> Step {
    Step::Answer(200, Vec::new(), text.to_owned())
}

fn found(path: &str, time: &str) -> String {
    format!(
        r#"{{"found":{{"name":"{}"}},"readTime":"{time}"}}"#,
        name(path)
    )
}

const EARLY: &str = "2026-12-19T10:00:01Z";
const LATE: &str = "2026-12-19T10:00:02Z";

#[test]
fn a_listing_page_whose_body_breaks_off_is_asked_again() {
    covers!("ARC-052");
    let page = format!(r#"{{"documents":[{{"name":"{}"}}]}}"#, name("c/d"));
    for missing in [false, true] {
        // Broken off near its end, the second attempt starts from nothing.
        let steps = vec![broken_after(page.split_at(page.len() - 2).0), whole(&page)];
        let (got, sent) = scripted(steps, 5, async |runner| {
            let (google, c) = (google(), collection("c"));
            if missing {
                list_with_missing(runner, &google, &c, page_size(10), None).await
            } else {
                list_documents(runner, &google, &c, page_size(10), None).await
            }
        });
        assert_eq!(sent, 2);
        assert_eq!(got.unwrap().entries.len(), 1);
    }
}

/// FS-140: the documents of an attempt that broke off were returned too, whether a later attempt
/// succeeds, every attempt breaks off, or the last page cannot be read.
#[test]
fn a_listing_page_that_breaks_off_counts_every_attempt() {
    covers!("FS-140", "FS-142");
    let (d, e) = (name("c/d"), name("c/e"));
    let time = r#""createTime":"2026-12-19T10:00:00Z","updateTime":"2026-12-19T10:00:00Z""#;
    let page = format!(r#"{{"documents":[{{"name":"{d}",{time}}},{{"name":"{e}"}}]}}"#);
    let cut = || broken_after(page.split_at(page.len() - 2).0);
    let unread = format!("{}{{]}}", page.split_at(page.len() - 2).0);
    for missing in [false, true] {
        for (steps, attempts, times) in [
            (vec![whole(&page)], 5, 1),
            (vec![cut(), whole(&page)], 5, 2),
            (vec![cut(), cut()], 2, 2),
            (vec![cut(), whole(&unread)], 5, 2),
        ] {
            let sends = steps.len();
            let (got, sent) = scripted(steps, attempts, async |runner| {
                let (google, c) = (google(), collection("c"));
                if missing {
                    list_with_missing(runner, &google, &c, page_size(10), None).await
                } else {
                    list_documents(runner, &google, &c, page_size(10), None).await
                }
            });
            assert_eq!(sent, sends);
            let counts = got.map_or_else(|error| error.counts(), |page| page.counts);
            let expected = if missing {
                (times, times)
            } else {
                (2 * times, 0)
            };
            assert_eq!((counts.reads, counts.estimated_reads), expected);
        }
    }
}

#[test]
fn a_batch_read_whose_body_breaks_off_is_asked_again_and_counts_every_attempt() {
    covers!("ARC-052", "FS-140");
    let (d, e) = (found("c/d", LATE), found("c/e", EARLY));
    let steps = vec![
        broken_after(&format!("[{d},")),
        whole(&format!("[{},{e}]", found("c/d", EARLY))),
    ];
    let paths = [document("c/d"), document("c/e")];
    let (got, sent) = scripted(steps, 5, async |runner| {
        batch_get(runner, &google(), &paths, None).await
    });
    let got = got.unwrap();
    assert_eq!(sent, 2);
    assert_eq!(got.entries.len(), 2);
    // One document of the attempt that broke off, two of the one that ended; the time is that
    // of the answer returned.
    assert_eq!(got.counts.reads, 3);
    assert_eq!(got.read_time, Some(time(EARLY)));
}

#[test]
fn a_batch_read_that_fails_says_what_it_had_received() {
    covers!("FS-140", "FS-142");
    let paths = [document("c/d"), document("c/e"), document("c/f")];
    let received = format!(
        r#"[{},{{"missing":"{}"}},"#,
        found("c/d", EARLY),
        name("c/e")
    );
    // The connection breaks at every attempt, a later message cannot be read, a name is not
    // answered, and a refusal follows an attempt that broke off.
    let refused = Step::Answer(
        403,
        Vec::new(),
        r#"[{"error":{"code":403,"status":"PERMISSION_DENIED"}}]"#.to_owned(),
    );
    let cut = || broken_after(&received);
    for (steps, attempts, times) in [
        (vec![cut()], 1, 1),
        (vec![cut(), cut()], 2, 2),
        (vec![whole(&format!("{received}7]"))], 5, 1),
        (vec![whole(&format!("{received}{{}}]"))], 5, 1),
        (vec![cut(), refused], 5, 1),
    ] {
        let expected = steps.len();
        let (got, sent) = scripted(steps, attempts, async |runner| {
            batch_get(runner, &google(), &paths, None).await
        });
        let counts = got.unwrap_err().counts();
        assert_eq!(sent, expected);
        assert_eq!((counts.reads, counts.estimated_reads), (times, times));
    }
    // Refused at once, it had received nothing.
    let (got, _) = scripted(
        vec![Step::Answer(403, Vec::new(), String::new())],
        5,
        async |runner| batch_get(runner, &google(), &paths, None).await,
    );
    assert_eq!(got.unwrap_err().counts(), Counts::default());
}

/// A document that arrives counts even when it cannot be read or is not the one asked for: Google
/// read it before it sent it (FS-140).
#[test]
fn a_document_that_arrives_and_is_refused_is_counted() {
    covers!("FS-140");
    let paths = [document("c/d"), document("c/e")];
    let good = found("c/d", EARLY);
    let strange = found("c/x", EARLY);
    let unknown = r#""found":{"fields":{"a":{"newKindValue":1}},"#;
    let spoiled = good.replace("\"found\":{", unknown);
    assert_ne!(good, spoiled);
    for (answer, reads) in [
        (format!("[{good},{strange}]"), 2),
        (format!("[{spoiled}]"), 1),
    ] {
        let (got, _) = scripted(vec![whole(&answer)], 5, async |runner| {
            batch_get(runner, &google(), &paths, None).await
        });
        assert_eq!(got.unwrap_err().counts().reads, reads, "{answer}");
    }
}

#[test]
fn a_batch_reads_time_is_its_latest_whatever_the_order_of_the_messages() {
    covers!("FS-306");
    let paths = [document("c/d"), document("c/e")];
    for (first, second) in [(EARLY, LATE), (LATE, EARLY)] {
        let answer = format!("[{},{}]", found("c/d", first), found("c/e", second));
        let (got, _) = scripted(vec![whole(&answer)], 1, async |runner| {
            batch_get(runner, &google(), &paths, None).await
        });
        assert_eq!(got.unwrap().read_time, Some(time(LATE)));
    }
}
